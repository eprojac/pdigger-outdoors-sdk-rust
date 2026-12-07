//! What a log of messages says, kept in memory: what `Replay` and `testing::FakeUnit` answer from (SDK-DESIGN.md, 7.3).
//!
//! It answers as the unit does, so a saved recording and the unit it came from give the same results.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use crate::error::{ErrorCode, OutdoorsError, Result};
use crate::json::{Json, Object, object};
use crate::messages::Message;
use crate::models::{Alignment, CameraView, Counts, Event, Now, Place, Stop, Stream, Visit, ZoneStay};
use crate::recording::RecordingHeader;
use crate::text::{Names, has_load, load_state, said};
use crate::times::{DateTime, half_up, resolve};

/// A `now` message says what was there for this long; the history of a place with a camera reaches this far past its
/// newest data.
const NOW_MS: i64 = 5000;
/// The unit's step: at a place that only has recordings, now is the newest data rounded down to a whole step.
const TICK_MS: i64 = 200;
/// The most buckets of one answer.
const BUCKETS: i64 = 1000;
/// The type or the load of a visit whose type or load is not known, as a filter and in counts.
const UNKNOWN: &str = "none";
const DAY_MS: i64 = 86_400_000;
const HOUR_MS: i64 = 3_600_000;

/// Things by id, in the order they came.
pub(crate) struct Ordered<T> {
    at: HashMap<String, usize>,
    items: Vec<(String, T)>,
}

impl<T> Ordered<T> {
    pub(crate) fn new() -> Self {
        Self { at: HashMap::new(), items: Vec::new() }
    }

    pub(crate) fn get(&self, id: &str) -> Option<&T> {
        self.at.get(id).map(|at| &self.items[*at].1)
    }

    pub(crate) fn contains(&self, id: &str) -> bool {
        self.at.contains_key(id)
    }

    /// Puts it in the place of the one with this id, else behind all others.
    pub(crate) fn set(&mut self, id: &str, item: T) {
        match self.at.get(id) {
            Some(at) => self.items[*at].1 = item,
            None => {
                self.at.insert(id.to_owned(), self.items.len());
                self.items.push((id.to_owned(), item));
            }
        }
    }

    pub(crate) fn values(&self) -> impl Iterator<Item = &T> {
        self.items.iter().map(|(_, item)| item)
    }

    pub(crate) fn ids(&self) -> impl Iterator<Item = &str> {
        self.items.iter().map(|(id, _)| id.as_str())
    }
}

impl<T> Ordered<Vec<T>> {
    /// Puts it behind the others with this id.
    fn push(&mut self, id: &str, item: T) {
        match self.at.get(id) {
            Some(at) => self.items[*at].1.push(item),
            None => self.set(id, vec![item]),
        }
    }

    fn list(&self, id: &str) -> &[T] {
        self.get(id).map_or(&[], Vec::as_slice)
    }
}

/// Which visits are asked for.
#[derive(Debug, Clone, Default)]
pub(crate) struct VisitAsk<'a> {
    pub(crate) place: Option<&'a str>,
    pub(crate) stream: Option<&'a str>,
    pub(crate) kind: Option<&'a str>,
    pub(crate) type_: Option<&'a str>,
    pub(crate) load: Option<&'a str>,
    pub(crate) state: Option<&'a str>,
    pub(crate) zone: Option<&'a str>,
    pub(crate) complete: Option<bool>,
    pub(crate) min_s: Option<f64>,
    pub(crate) start: Option<DateTime>,
    pub(crate) end: Option<DateTime>,
}

impl VisitAsk<'_> {
    pub(crate) fn wants(&self, v: &Visit) -> bool {
        self.place.is_none_or(|place| v.place.as_deref() == Some(place))
            && self.stream.is_none_or(|stream| v.cameras.iter().any(|c| c.stream == stream))
            && self.kind.is_none_or(|kind| v.kind.as_deref() == Some(kind))
            && self.type_.is_none_or(|type_| said(&v.type_).unwrap_or(UNKNOWN) == type_)
            && self.load.is_none_or(|load| has_load(v) && load_state(v).unwrap_or(UNKNOWN) == load)
            && self.state.map_or(v.state != "merged", |state| v.state == state)
            && self.zone.is_none_or(|zone| v.zones.iter().any(|z| z.zone == zone))
            && self.complete.is_none_or(|complete| v.complete == complete)
            && self.min_s.is_none_or(|min_s| v.duration_s.unwrap_or(0.0) >= min_s)
            && self.start.zip(v.end).is_none_or(|(start, end)| end >= start)
            && self.end.is_none_or(|end| v.start.ms() <= last_ms(end))
    }
}

/// Which events are asked for.
#[derive(Debug, Clone, Default)]
pub(crate) struct EventAsk<'a> {
    pub(crate) place: Option<&'a str>,
    pub(crate) stream: Option<&'a str>,
    pub(crate) visit: Option<&'a str>,
    pub(crate) kind: Option<&'a str>,
    pub(crate) start: Option<DateTime>,
    pub(crate) end: Option<DateTime>,
}

impl EventAsk<'_> {
    pub(crate) fn wants(&self, e: &Event) -> bool {
        let same = |wanted: Option<&str>, is: &Option<String>| wanted.is_none() || wanted == is.as_deref();
        same(self.place, &e.place)
            && same(self.stream, &e.stream)
            && same(self.visit, &e.visit)
            && self.kind.is_none_or(|kind| e.kind == kind)
            && self.start.is_none_or(|start| e.time >= start)
            && self.end.is_none_or(|end| e.time.ms() <= last_ms(end))
    }
}

/// What is counted.
#[derive(Debug, Clone, Default)]
pub(crate) struct CountAsk<'a> {
    pub(crate) place: Option<&'a str>,
    pub(crate) stream: Option<&'a str>,
    pub(crate) kind: Option<&'a str>,
    pub(crate) zone: Option<&'a str>,
    pub(crate) min_s: Option<f64>,
    pub(crate) start: Option<DateTime>,
    pub(crate) end: Option<DateTime>,
    pub(crate) bucket: Option<&'a str>,
}

/// What is known after some messages.
pub(crate) struct History {
    pub(crate) names: Arc<Names>,
    /// Of a saved stretch of time: only what its times hold.
    saved: Option<RecordingHeader>,
    /// The kinds of message the recording was saved with (none: all).
    kinds: Vec<String>,
    places: Ordered<Place>,
    streams: Ordered<Stream>,
    visits: Ordered<Arc<Visit>>,
    closings: Ordered<Arc<Visit>>,
    events: Vec<Arc<Event>>,
    alignments: Ordered<Vec<(Option<DateTime>, Arc<Alignment>)>>,
    nows: Ordered<Vec<(DateTime, Arc<Now>)>>,
}

impl History {
    /// `stretch`: of a saved stretch of time only what its header's times hold.
    pub(crate) fn new(header: Option<&RecordingHeader>, stretch: bool) -> Self {
        let saved = header.filter(|header| stretch && header.start.or(header.end).is_some()).cloned();
        let mut history = Self {
            names: Names::none(),
            saved,
            kinds: header.map(|header| header.kinds.clone()).unwrap_or_default(),
            places: Ordered::new(),
            streams: Ordered::new(),
            visits: Ordered::new(),
            closings: Ordered::new(),
            events: Vec::new(),
            alignments: Ordered::new(),
            nows: Ordered::new(),
        };
        if let Some(header) = header {
            history.names = Arc::new(header.names());
            header.places.iter().for_each(|p| history.places.set(&p.id, p.clone()));
            header.streams.iter().for_each(|s| history.streams.set(&s.id, s.clone()));
            for a in &header.alignments {
                history.alignments.set(&a.place, vec![(a.updated, Arc::new(a.clone()))]);
            }
        }
        history
    }

    /// Takes one more message, in the order of the log.
    pub(crate) fn add(&mut self, message: &Message) {
        match message {
            Message::Visit(m) => self.add_visit(&m.visit),
            Message::Event(m) => self.events.push(Arc::clone(&m.event)),
            Message::Alignment(m) => {
                let at = m.alignment.updated.or(m.time);
                self.alignments.push(&m.alignment.place, (at, Arc::clone(&m.alignment)));
            }
            Message::Stream(m) => self.streams.set(&m.stream.id, Stream::clone(&m.stream)),
            Message::Now(m) => {
                if let Some(time) = m.now.time {
                    self.nows.push(&m.now.place, (time, Arc::clone(&m.now)));
                }
            }
            _ => {}
        }
    }

    /// Takes a version of a visit: the highest `rev` counts, then the last state, then the later message.
    pub(crate) fn add_visit(&mut self, v: &Arc<Visit>) {
        if self.visits.get(&v.id).is_none_or(|known| version(v) >= version(known)) {
            self.visits.set(&v.id, Arc::clone(v));
        }
        if v.state == "closed" && !self.closings.contains(&v.id) {
            self.closings.set(&v.id, Arc::clone(v));
        }
    }

    // ---- what there is ----------------------------------------------------------------------------------------------
    /// The places of the header, then those only the messages name.
    pub(crate) fn places(&self) -> Vec<Place> {
        let mut places: Vec<Place> = self.places.values().cloned().collect();
        let streams = self.streams();
        let of_visits = self.visits.values().filter_map(|v| v.place.as_deref());
        for id in of_visits.chain(self.alignments.ids()).chain(self.nows.ids()) {
            if places.iter().all(|p| p.id != id) {
                let here = streams.iter().filter(|s| s.place.as_deref() == Some(id)).map(|s| s.id.as_str());
                let here: Vec<&str> = here.collect();
                let fields = [("id", id.into()), ("name", id.into()), ("streams", here.into()), ("live", false.into())];
                places.extend(Place::read(&object(fields).into()));
            }
        }
        places
    }

    /// The streams of the header and of the messages, then those only the visits name.
    pub(crate) fn streams(&self) -> Vec<Stream> {
        let mut known: Vec<Stream> = self.streams.values().cloned().collect();
        let mut more: Ordered<Stream> = Ordered::new();
        for v in self.visits.values() {
            for c in v.cameras.iter().filter(|c| !self.streams.contains(&c.stream)) {
                if !more.contains(&c.stream) {
                    let id = c.stream.as_str();
                    let fields = [
                        ("id", id.into()),
                        ("name", id.into()),
                        ("place", v.place.as_deref().into()),
                        ("kind", "recording".into()),
                        ("state", "stored".into()),
                    ];
                    Stream::read(&object(fields).into()).into_iter().for_each(|s| more.set(id, s));
                }
            }
        }
        known.extend(more.items.into_iter().map(|(_, s)| s));
        known
    }

    pub(crate) fn place(&self, id: &str) -> Result<Place> {
        self.places().into_iter().find(|p| p.id == id).ok_or_else(|| not_found("place", id))
    }

    pub(crate) fn stream(&self, id: &str) -> Result<Stream> {
        self.streams().into_iter().find(|s| s.id == id).ok_or_else(|| not_found("stream", id))
    }

    /// The place and the stream that filter a list: the unit's, and the stream at the place (a wrong one is an
    /// `invalid_param`, as the unit says; where an id is part of what is asked for, it is `not_found`).
    pub(crate) fn check(&self, place: Option<&str>, stream: Option<&str>) -> Result<()> {
        if let Some(place) = place {
            one_of(self.places().iter().map(|p| p.id.as_str()), place, "place")?;
        }
        if let Some(stream) = stream {
            one_of(self.streams().iter().map(|s| s.id.as_str()), stream, "stream")?;
            if let (Some(place), Some(found)) = (place, self.stream(stream)?.place)
                && place != found
            {
                return Err(OutdoorsError::invalid("stream", format!("stream '{stream}' is not at place '{place}'")));
            }
        }
        Ok(())
    }

    /// A `no_data` error when the recording was saved without this kind of message: its header's `kinds` leave it out,
    /// and it holds none.
    pub(crate) fn holds(&self, kind: &str) -> Result<()> {
        let held = if kind == "visit" { !self.visits.items.is_empty() } else { !self.events.is_empty() };
        if self.kinds.is_empty() || self.kinds.iter().any(|k| k == kind) || held {
            return Ok(());
        }
        Err(OutdoorsError::no_data(format!("the recording holds no {kind}s: it was saved without them"))
            .with_status(404))
    }

    /// Whether a place only has recordings: the recording names its streams, and none is a camera. Then its history ends
    /// with its data, as the unit's does once they are over.
    pub(crate) fn recorded(&self, place: &str) -> bool {
        let mut named = self.streams.values().filter(|s| s.place.as_deref() == Some(place)).peekable();
        named.peek().is_some() && named.all(|s| s.kind.as_deref() != Some("camera"))
    }

    /// Every visit, also of a recording saved without them (there are none then).
    pub(crate) fn all_visits(&self) -> impl Iterator<Item = &Arc<Visit>> {
        self.visits.values()
    }

    /// The first and the newest data of a place or a stream; a `no_data` error when there is none.
    pub(crate) fn bounds(&self, place: Option<&str>, stream: Option<&str>) -> Result<(DateTime, DateTime)> {
        let visits = VisitAsk { place, stream, ..VisitAsk::default() };
        let events = EventAsk { place, stream, ..EventAsk::default() };
        let of_visits = self.visits.values().filter(|v| visits.wants(v)).flat_map(|v| [v.start, last_seen(v)]);
        let of_events = self.events.iter().filter(|e| events.wants(e)).map(|e| e.time);
        let nows = self.nows.items.iter().filter(|(id, _)| stream.is_none() && place.is_none_or(|place| id == place));
        let of_nows = nows.flat_map(|(_, nows)| nows.iter().map(|(time, _)| *time));
        let of_saved = self.saved.iter().flat_map(|header| header.times_of(place, stream));
        let mut bounds: Option<(DateTime, DateTime)> = None;
        for t in of_visits.chain(of_events).chain(of_nows).chain(of_saved) {
            bounds = Some(bounds.map_or((t, t), |(first, newest)| (first.min(t), newest.max(t))));
        }
        if let Some((saved, (first, newest))) = self.saved.as_ref().zip(bounds) {
            let (first, newest) = (first.max(saved.start.unwrap_or(first)), newest.min(saved.end.unwrap_or(newest)));
            bounds = (first <= newest).then_some((first, newest));
        }
        let what = match (stream, place) {
            (Some(stream), _) => format!("stream '{stream}' has no data"),
            (None, Some(place)) => format!("place '{place}' has no data"),
            (None, None) => "there is no data".to_owned(),
        };
        bounds.ok_or_else(|| OutdoorsError::no_data(what).with_status(404))
    }

    /// What a time parameter means here: the newest data stands for now.
    pub(crate) fn time(&self, text: &str, role: &str, place: Option<&str>, stream: Option<&str>) -> Result<DateTime> {
        let bounds = self.bounds(place, stream).ok();
        resolve(text, role, bounds.map(|b| b.1), bounds.filter(|_| stream.is_some()).map(|b| b.0))
    }

    // ---- visits and events ------------------------------------------------------------------------------------------
    /// The visits as they are known now, by start, then id. Nobody is still there at a time nothing is known of.
    pub(crate) fn visits(&self, ask: &VisitAsk<'_>) -> Result<Vec<Arc<Visit>>> {
        self.holds("visit")?;
        let mut found: Vec<Arc<Visit>> = self.visits.values().filter(|v| ask.wants(v)).cloned().collect();
        if let Some(start) = ask.start {
            let open = found.iter().filter(|v| v.state == "open").map(|v| v.place.clone());
            let places: HashSet<Option<String>> = open.collect();
            let known: HashSet<Option<String>> =
                places.into_iter().filter(|place| self.known(place.as_deref(), start)).collect();
            found.retain(|v| v.state != "open" || known.contains(&v.place));
        }
        found.sort_by(|a, b| (a.start, &a.id).cmp(&(b.start, &b.id)));
        Ok(found)
    }

    /// Whether anything is known of a place at a time or later. A camera goes on when nothing is there.
    fn known(&self, place: Option<&str>, t: DateTime) -> bool {
        let camera = |s: &Stream| s.kind.as_deref() == Some("camera") && s.place.as_deref() == place;
        let of = if self.streams().iter().any(camera) { None } else { place };
        self.bounds(of, None).is_ok_and(|(_, newest)| t <= newest)
    }

    pub(crate) fn visit(&self, id: &str) -> Result<Arc<Visit>> {
        self.visits.get(id).cloned().ok_or_else(|| not_found("visit", id))
    }

    /// Every visit as it was when it closed, in the order they ended.
    pub(crate) fn closings(&self) -> Result<Vec<Arc<Visit>>> {
        self.holds("visit")?;
        let mut found: Vec<Arc<Visit>> = self.closings.values().cloned().collect();
        found.sort_by(|a, b| ended(a).cmp(&ended(b)));
        Ok(found)
    }

    /// The events by time, then id.
    pub(crate) fn events(&self, ask: &EventAsk<'_>) -> Result<Vec<Arc<Event>>> {
        self.holds("event")?;
        let mut found: Vec<Arc<Event>> = self.events.iter().filter(|e| ask.wants(e)).cloned().collect();
        let key = |e: &Event| (e.time, e.id.clone().unwrap_or_default());
        found.sort_by_key(|e| key(e));
        Ok(found)
    }

    // ---- one moment -------------------------------------------------------------------------------------------------
    /// What was at a place: as its last `now` message of the seconds before says, else from the visits. At a place that
    /// only has recordings, a time after the newest data's step is told as of that step, and there is nothing after the
    /// newest data.
    pub(crate) fn at(&self, place: &str, t: DateTime, kind: Option<&str>, stream: Option<&str>) -> Result<Now> {
        self.place(place)?;
        self.holds("visit")?;
        let (first, newest) = self.bounds(Some(place), None)?;
        let over = self.recorded(place);
        let latest = if over { newest } else { newest.plus_ms(NOW_MS) };
        let latest = self.saved.as_ref().and_then(|saved| saved.end).map_or(latest, |end| latest.min(end));
        if !(first <= t && t <= latest) {
            let words = format!("place '{place}' has data from {first} to {newest}");
            return Err(OutdoorsError::no_data(words).with_status(404));
        }
        self.picture(place, t, if over { t.min(last_tick(newest)) } else { t }, kind, stream)
    }

    /// What was at a place at a time (`seen`), told as of another (`t`).
    fn picture(
        &self,
        place: &str,
        t: DateTime,
        seen: DateTime,
        kind: Option<&str>,
        stream: Option<&str>,
    ) -> Result<Now> {
        let before = self.nows.list(place).iter().filter(|(time, _)| *time <= seen);
        // the last one; of equal times the first
        let age = |time: &DateTime| seen.ms() - time.ms();
        let last = before.min_by_key(|(time, _)| age(time)).filter(|(time, _)| age(time) <= NOW_MS);
        let raw = match last {
            Some((_, now)) => {
                let objects: Vec<Json> = now.objects.iter().map(|o| o.raw.0.clone().into()).collect();
                now.raw.0.with([("objects", objects.into())])
            }
            None => {
                let mut here = self.visits(&VisitAsk { place: Some(place), ..VisitAsk::default() })?;
                here.retain(|v| holds(Some(v.start), v.end, seen));
                here.sort_by(|a, b| a.id.cmp(&b.id));
                let count = |kind| here.iter().filter(|v| v.kind.as_deref() == Some(kind)).count() as i64;
                let brief = |a: &Arc<Alignment>| {
                    object([("state", a.state.as_str().into()), ("text", a.text.as_deref().into())])
                };
                let objects: Vec<Json> = here.iter().map(|v| object_of(v, seen).into()).collect();
                object([
                    ("place", place.into()),
                    ("vehicles", count("vehicle").into()),
                    ("people", count("person").into()),
                    ("objects", objects.into()),
                    ("alignment", self.alignment_at(place, seen).map(brief).into()),
                ])
            }
        };
        let raw = raw.with([("time", t.into()), ("live", false.into()), ("age_s", Json::Null)]);
        narrowed(Now::read(&raw.into(), &self.names)?, kind, stream)
    }

    /// What was at a place at the end of the data; of a place that only has recordings, at its newest step.
    pub(crate) fn now(&self, place: &str, kind: Option<&str>, stream: Option<&str>) -> Result<Now> {
        self.place(place)?;
        self.holds("visit")?;
        let newest = self.bounds(Some(place), None)?.1;
        if !self.recorded(place) {
            return self.at(place, newest, kind, stream);
        }
        let tick = last_tick(newest);
        self.picture(place, tick, tick, kind, stream)
    }

    /// The alignment a place had at a time (one without a time counts for all times).
    fn alignment_at(&self, place: &str, t: DateTime) -> Option<&Arc<Alignment>> {
        self.alignments.list(place).iter().rfind(|(at, _)| at.is_none_or(|at| at <= t)).map(|(_, a)| a)
    }

    /// The last alignment of a place.
    pub(crate) fn alignment(&self, place: &str) -> Result<Alignment> {
        if let Some((_, a)) = self.alignments.list(place).last() {
            return Ok(Alignment::clone(a));
        }
        let p = self.place(place)?;
        let none = || OutdoorsError::no_data(format!("place '{place}' has no alignment")).with_status(404);
        let brief = p.alignment.filter(|brief| brief.state.is_some()).ok_or_else(none)?;
        let fields = [
            ("place", place.into()),
            ("state", brief.state.into()),
            ("reference", Json::Null),
            ("units", p.units.into()),
            ("updated", Json::Null),
            ("text", brief.text.into()),
            ("streams", Vec::<Json>::new().into()),
            ("pairs", Vec::<Json>::new().into()),
        ];
        Alignment::read(&object(fields).into())
    }

    // ---- counts -----------------------------------------------------------------------------------------------------
    /// How many came and left, in all and by the hour or day of UTC.
    pub(crate) fn counts(&self, ask: &CountAsk<'_>) -> Result<Counts> {
        if let Some(place) = ask.place {
            self.place(place)?;
        }
        self.holds("visit")?;
        let (place, stream, kind) = (ask.place, ask.stream, ask.kind);
        let window = match (ask.start, ask.end) {
            (Some(start), Some(end)) => (start, end),
            // what is not given is the data's, or the other end where all the data is beyond that
            (start, end) => {
                let (first, newest) = self.bounds(place, stream)?;
                let from = start.unwrap_or_else(|| end.map_or(first, |end| first.min(end)));
                (from, end.unwrap_or_else(|| start.map_or(newest, |start| newest.max(start))))
            }
        };
        let visits =
            self.visits(&VisitAsk { place, stream, kind, zone: ask.zone, min_s: ask.min_s, ..VisitAsk::default() })?;
        count_visits(visits.iter().map(|v| &**v), place, kind, window, ask.bucket)
    }
}

/// A picture of a place with only its vehicles or people, and only what one stream sees; as it is without both.
pub(crate) fn narrowed(now: Now, kind: Option<&str>, stream: Option<&str>) -> Result<Now> {
    if kind.is_none() && stream.is_none() {
        return Ok(now);
    }
    let seen = |o: &crate::models::YardObject, stream: &str| {
        o.cameras.iter().any(|camera| camera == stream) || o.tracks.contains_key(stream)
    };
    let kept = now.objects.iter().filter(|o| {
        kind.is_none_or(|kind| o.kind.as_deref() == Some(kind)) && stream.is_none_or(|stream| seen(o, stream))
    });
    let (mut vehicles, mut people, mut objects) = (0, 0, Vec::new());
    for o in kept {
        vehicles += i64::from(o.kind.as_deref() == Some("vehicle"));
        people += i64::from(o.kind.as_deref() == Some("person"));
        objects.push(Json::from(o.raw.0.clone()));
    }
    let fields = [("vehicles", vehicles.into()), ("people", people.into()), ("objects", objects.into())];
    Now::read(&now.raw.0.with(fields).into(), &now.names.0)
}

/// Counts as the unit makes them (SDK-DESIGN.md, 7.4): a visit came at its start and left at its end; types and loads are
/// of those that came, the stays of those that left. The last moment counts in, unless a bucket starts there.
pub(crate) fn count_visits<'a>(
    visits: impl IntoIterator<Item = &'a Visit>,
    place: Option<&str>,
    kind: Option<&str>,
    (start, end): (DateTime, DateTime),
    bucket: Option<&str>,
) -> Result<Counts> {
    let (lo, hi) = (start.ms(), start.ms().max(end.ms()));
    // the last moment that counts, and how many buckets there are after the first
    let last_of = |step: i64| if hi % step == 0 && hi > lo { hi - 1 } else { hi };
    let more_of = |step: i64| last_of(step).div_euclid(step) - lo.div_euclid(step);
    // days when there would be too many hours
    let name = bucket.unwrap_or(if more_of(HOUR_MS) < BUCKETS { "hour" } else { "day" });
    let step = match name {
        "hour" => HOUR_MS,
        "day" => DAY_MS,
        _ => return Err(OutdoorsError::invalid("bucket", format!("bucket is hour or day, not '{name}'"))),
    };
    let last = last_of(step);
    let first_bucket = lo.div_euclid(step);
    let bucket_of = |ms: i64| ms.div_euclid(step) - first_bucket;
    if more_of(step) >= BUCKETS {
        let more = if name == "day" { "" } else { " or bucket=day" };
        let words = format!("more than {BUCKETS} buckets: ask for a shorter time{more}");
        return Err(OutdoorsError::invalid("bucket", words));
    }
    let mut tallies: Vec<Tally> = (0..=bucket_of(last)).map(|_| Tally::default()).collect();
    let mut total = Tally::default();
    for v in visits.into_iter().filter(|v| v.state != "merged") {
        let came = v.start.ms();
        if (lo..=last).contains(&came) {
            tallies[bucket_of(came) as usize].came(v);
            total.came(v);
        }
        let left = v.end.filter(|_| v.state == "closed").map(DateTime::ms);
        if let Some(left) = left.filter(|left| (lo..=last).contains(left)) {
            tallies[bucket_of(left) as usize].gone(v);
            total.gone(v);
        }
    }
    let row = |(i, tally): (usize, Tally)| {
        let edge = |i: usize| (first_bucket + i as i64) * step;
        let (start, end) = (DateTime::from_ms(lo.max(edge(i))), DateTime::from_ms(hi.min(edge(i + 1))));
        Json::from(tally.data().with([("start", start.into()), ("end", end.into())]))
    };
    let rows: Vec<Json> = tallies.into_iter().enumerate().map(row).collect();
    let fields = [
        ("place", place.into()),
        ("kind", kind.into()),
        ("from", DateTime::from_ms(lo).into()),
        ("to", DateTime::from_ms(hi).into()),
        ("bucket", name.into()),
        ("buckets", rows.into()),
        ("total", total.data().into()),
    ];
    Counts::read(&object(fields).into())
}

/// What came and left in one stretch of time.
#[derive(Default)]
struct Tally {
    arrived: i64,
    types: BTreeMap<String, i64>,
    loads: BTreeMap<String, i64>,
    /// In milliseconds.
    stays: Vec<i64>,
}

impl Tally {
    fn came(&mut self, v: &Visit) {
        self.arrived += 1;
        *self.types.entry(said(&v.type_).unwrap_or(UNKNOWN).to_owned()).or_default() += 1;
        if has_load(v) {
            *self.loads.entry(load_state(v).unwrap_or(UNKNOWN).to_owned()).or_default() += 1;
        }
    }

    fn gone(&mut self, v: &Visit) {
        self.stays.push(half_up(v.duration_s.unwrap_or(0.0) * 1000.0));
    }

    fn data(self) -> Object {
        let seconds = |ms: i64| ms as f64 / 1000.0;
        let longest = self.stays.iter().max().map(|ms| seconds(*ms));
        let mean = longest.map(|_| {
            let sum: i64 = self.stays.iter().sum();
            seconds(half_up(sum as f64 / self.stays.len() as f64))
        });
        object([
            ("arrived", self.arrived.into()),
            ("left", (self.stays.len() as i64).into()),
            ("by_type", self.types.into()),
            ("by_load", self.loads.into()),
            ("longest_s", longest.into()),
            ("mean_s", mean.into()),
        ])
    }
}

/// The last millisecond of a stretch of time: its end counts in, unless it is midnight (UTC), so that days share nothing.
pub(crate) fn last_ms(end: DateTime) -> i64 {
    if end.ms() % DAY_MS == 0 { end.ms() - 1 } else { end.ms() }
}

/// What orders a visit's versions.
pub(crate) fn version(v: &Visit) -> (i64, i64) {
    let rank = match v.state.as_str() {
        "closed" => 1,
        "merged" => 2,
        _ => 0,
    };
    (v.rev.unwrap_or(0), rank)
}

/// What orders visits by their end.
pub(crate) fn ended(v: &Visit) -> (DateTime, &str) {
    (v.end.unwrap_or(v.start), &v.id)
}

/// The newest time a visit tells of.
pub(crate) fn last_seen(v: &Visit) -> DateTime {
    v.end.unwrap_or_else(|| v.start.plus_ms(half_up(v.duration_s.unwrap_or(0.0) * 1000.0)))
}

/// The last whole step of the unit (`TICK_MS`) at or before a time.
fn last_tick(t: DateTime) -> DateTime {
    DateTime::from_ms(t.ms() - t.ms().rem_euclid(TICK_MS))
}

/// An `invalid_param` error unless the id is one of the ids.
fn one_of<'a>(ids: impl Iterator<Item = &'a str>, id: &str, what: &str) -> Result<()> {
    let ids: Vec<&str> = ids.collect();
    if ids.contains(&id) {
        return Ok(());
    }
    Err(OutdoorsError::invalid(what, format!("{what} is {}, not '{id}'", ids.join(", "))))
}

fn not_found(what: &str, id: &str) -> OutdoorsError {
    OutdoorsError::new(ErrorCode::NotFound, format!("no {what} '{id}'")).with_status(404).with_field(what)
}

/// Whether a stretch of time, maybe without an end, holds a moment.
fn holds(start: Option<DateTime>, end: Option<DateTime>, t: DateTime) -> bool {
    start.is_some_and(|start| start <= t) && end.is_none_or(|end| t <= end)
}

/// What a visit says about its object at a time: no position, but the rest.
fn object_of(v: &Visit, t: DateTime) -> Object {
    let stop = v.stops.iter().find(|s: &&Stop| holds(Some(s.start), s.end, t));
    let seen: Vec<&CameraView> = v.cameras.iter().filter(|c| holds(c.start, c.end, t)).collect();
    let before = v.cameras.iter().filter_map(|c| c.end).filter(|end| *end <= t).max();
    let last = if seen.is_empty() { before.unwrap_or(v.start) } else { t };
    let mut zones: Vec<&str> = Vec::new();
    for z in v.zones.iter().filter(|z: &&ZoneStay| holds(Some(z.start), z.end, t)) {
        if !zones.contains(&z.zone.as_str()) {
            zones.push(&z.zone);
        }
    }
    let mut tracks = Object::default();
    for c in &seen {
        if let Some(track) = c.tracks.last() {
            tracks = tracks.with([(c.stream.as_str(), track.into())]);
        }
    }
    object([
        ("id", v.id.as_str().into()),
        ("visit", v.id.as_str().into()),
        ("kind", v.kind.as_deref().into()),
        ("type", v.type_.as_deref().into()),
        ("label", v.label.as_deref().into()),
        ("type_sure", v.type_sure.into()),
        ("description", v.description.as_deref().into()),
        ("position", Json::Null),
        ("heading_deg", Json::Null),
        ("size_m", Json::Null),
        ("speed_mps", Json::Null),
        ("state", if stop.is_some() { "standing" } else { "unknown" }.into()),
        ("since", stop.map(|s| s.start).into()),
        ("seen", last.into()),
        ("cameras", seen.iter().map(|c| c.stream.as_str()).collect::<Vec<_>>().into()),
        ("tracks", tracks.into()),
        ("boxes", Object::default().into()),
        ("zones", zones.into()),
        ("load", v.load.as_ref().map(|load| load.raw.0.clone()).into()),
        ("cargo", v.cargo.as_ref().map(|cargo| cargo.raw.0.clone()).into()),
    ])
}

/// The states a visit can be in.
const VISIT_STATES: [&str; 3] = ["open", "closed", "merged"];

/// A state that the unit knows, or `invalid_param` in its words.
pub(crate) fn check_state(state: Option<&str>) -> Result<()> {
    match state {
        Some(state) if !VISIT_STATES.contains(&state) => {
            Err(OutdoorsError::invalid("state", format!("state is {}, not '{state}'", VISIT_STATES.join(", "))))
        }
        _ => Ok(()),
    }
}

/// A shortest stay that the unit takes (as the yard sends it: a number from 0 to 1e8), or `invalid_param` in its words.
pub(crate) fn check_min_s(min_s: Option<f64>) -> Result<()> {
    let Some(min_s) = min_s else { return Ok(()) };
    let text = min_s.to_string();
    let (whole, decimals) = text.split_once('.').unwrap_or((&text, "0"));
    let digits = |part: &str, most: usize| (1..=most).contains(&part.len()) && part.bytes().all(|b| b.is_ascii_digit());
    if digits(whole, 9) && digits(decimals, 20) && min_s <= 1e8 {
        return Ok(());
    }
    let shown: String = text.chars().take(40).collect();
    Err(OutdoorsError::invalid("min_s", format!("min_s is a number of seconds from 0 to 1e+08, not '{shown}'")))
}
