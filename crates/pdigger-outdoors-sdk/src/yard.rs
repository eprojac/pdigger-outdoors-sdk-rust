//! Simple mode: one object for a unit, results that describe themselves (SDK-DESIGN.md, 2).

use std::fmt;
use std::path::Path;
use std::sync::Arc;

use crate::api::{GetCounts, GetNow, ListEvents, ListStreams, ListVisits};
use crate::calls::{self, Fetch, Picture};
use crate::core::Core;
use crate::error::{OutdoorsError, Result};
use crate::history::{count_visits, narrowed};
use crate::live::{self, Pages, SaveAsk};
use crate::messages::LOGGED;
use crate::models::{Alignment, Counts, Event, Now, Place, Root, Stream};
use crate::queries::{
    CountsQuery, EventsQuery, FollowQuery, NowQuery, PictureQuery, SaveQuery, VisitsQuery, kinds_or, only_place,
    only_stream, read_kind, read_limit, read_times, vehicles_unless,
};
use crate::report::{Results, VisitReport, Visits};
use crate::save::Saved;
use crate::settings::ClientOptions;
use crate::stream::AsyncStream;
use crate::times::When;

/// A unit: what is in the yard now, and what was there before.
///
/// ```no_run
/// # async fn example() -> pdigger_outdoors_sdk::Result<()> {
/// use pdigger_outdoors_sdk::{VisitsQuery, Yard};
///
/// let yard = Yard::new(())?;
/// println!("{}", yard.visits(VisitsQuery::new().last("2h")).await?.describe());
/// # Ok(())
/// # }
/// ```
///
/// Clones, and yards narrowed to a place or a stream, share one connection. In code that is not async use
/// [`blocking::Yard`](crate::blocking::Yard): it has the same calls.
#[derive(Clone)]
pub struct Yard {
    core: Arc<Core>,
    place: Option<String>,
    stream: Option<String>,
}

impl fmt::Debug for Yard {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Yard({})", self.url())
    }
}

/// The place and the stream a call is about.
type Where = (Option<String>, Option<String>);

impl Yard {
    /// The yard of the unit at an address (`()`: the usual one), or with other [`ClientOptions`]. Nothing is sent yet.
    pub fn new(options: impl Into<ClientOptions>) -> Result<Self> {
        Ok(Self { core: options.into().connect()?, place: None, stream: None })
    }

    /// The unit's address.
    pub fn url(&self) -> &str {
        &self.core.url
    }

    /// Nothing more is sent, by clones and narrowed yards neither; what is open stays open until it is dropped.
    pub fn close(&self) {
        self.core.close();
    }

    // ---- narrowing --------------------------------------------------------------------------------------------------
    /// The same yard, narrowed to one place: every call is about it.
    pub fn place(&self, place: &str) -> Self {
        Self { core: Arc::clone(&self.core), place: Some(place.to_owned()), stream: None }
    }

    /// The same yard, narrowed to one camera or recording: every call is about what it saw.
    pub fn stream(&self, stream: &str) -> Self {
        Self { core: Arc::clone(&self.core), place: None, stream: Some(stream.to_owned()) }
    }

    /// What a call is about: its own arguments, else what this yard is narrowed to.
    fn scope(&self, place: Option<String>, stream: Option<String>) -> Where {
        if place.is_none() && stream.is_none() {
            return (self.place.clone(), self.stream.clone());
        }
        (place.or_else(|| self.place.clone()), stream)
    }

    async fn fetch<T: 'static>(&self, call: Fetch<T>) -> Result<T> {
        self.core.fetch(&call).await
    }

    /// The one place a call is about.
    async fn one_place(&self, place: Option<String>, stream: Option<&str>) -> Result<String> {
        if let Some(place) = place {
            return Ok(place);
        }
        if let Some(stream) = stream
            && let Some(place) = self.fetch(calls::get_stream(stream)).await?.place
        {
            return Ok(place);
        }
        only_place(self.fetch(calls::list_places()).await?.into_iter().map(|p| p.id).collect())
    }

    // ---- what there is ----------------------------------------------------------------------------------------------
    /// What the unit is.
    pub async fn about(&self) -> Result<Root> {
        self.fetch(calls::get_root()).await
    }

    /// The cameras and recordings.
    pub async fn streams(&self) -> Result<Results<Stream>> {
        let streams = self.fetch(calls::list_streams(ListStreams { place: self.place.clone(), kind: None })).await?;
        Ok(streams.into_iter().filter(|s| self.stream.as_ref().is_none_or(|id| *id == s.id)).collect())
    }

    /// The places.
    pub async fn places(&self) -> Result<Results<Place>> {
        let here = |p: &Place| {
            self.place.as_ref().is_none_or(|id| *id == p.id)
                && self.stream.as_ref().is_none_or(|id| p.streams.contains(id))
        };
        Ok(self.fetch(calls::list_places()).await?.into_iter().filter(here).collect())
    }

    /// How a place's cameras are tied together.
    pub async fn alignment<'a>(&self, place: impl Into<Option<&'a str>>) -> Result<Alignment> {
        let (place, stream) = self.scope(place.into().map(str::to_owned), None);
        let place = self.one_place(place, stream.as_deref()).await?;
        self.fetch(calls::get_alignment(&place)).await
    }

    // ---- one moment -------------------------------------------------------------------------------------------------
    /// What is at a place now.
    pub async fn now(&self, query: impl Into<NowQuery>) -> Result<Now> {
        self.moment(None, query.into()).await
    }

    /// What was at a place at a time, such as `"2026-11-06T09:30:00Z"`, `"-15m"` or a [`DateTime`](crate::DateTime).
    pub async fn at(&self, time: impl Into<When>, query: impl Into<NowQuery>) -> Result<Now> {
        self.moment(Some(time.into()), query.into()).await
    }

    async fn moment(&self, at: Option<When>, NowQuery { place, kind }: NowQuery) -> Result<Now> {
        let at = at.map(|at| at.param("at")).transpose()?.map(When::from);
        let kind = read_kind(kind.as_deref())?.map(str::to_owned);
        let (place, stream) = self.scope(place, None);
        let place = self.one_place(place, stream.as_deref()).await?;
        let call = calls::get_now(&place, GetNow { at, kind }, self.core.names().await)?;
        narrowed(self.fetch(call).await?, None, stream.as_deref())
    }

    /// What is at a place, about once a second, for as long as you read on.
    pub fn watch(&self, query: impl Into<NowQuery>) -> AsyncStream<Now> {
        let (yard, NowQuery { place, kind }) = (self.clone(), query.into());
        AsyncStream::new(|out| async move {
            let kind = read_kind(kind.as_deref())?.map(str::to_owned);
            let (place, stream) = yard.scope(place, None);
            let place = yard.one_place(place, stream.as_deref()).await?;
            live::watch(yard.core, place, kind, stream, out).await
        })
    }

    // ---- visits -----------------------------------------------------------------------------------------------------
    /// The visits of a stretch of time, oldest first: `since` and `until`, or `last`, or `day`; without any of them, all
    /// there are.
    pub async fn visits(&self, query: impl Into<VisitsQuery>) -> Result<Visits> {
        let q = query.into();
        let (from, to) = q.window()?;
        let limit = read_limit(q.limit)?;
        let kind = vehicles_unless(&q.kind)?.map(str::to_owned);
        let (place, stream) = self.scope(q.place, q.stream);
        let call = calls::list_visits(ListVisits {
            place,
            stream,
            kind,
            type_: q.type_,
            load: q.load,
            state: q.state.clone(),
            zone: q.zone,
            complete: q.complete,
            min_s: q.min_s,
            from_: from.map(When::from),
            to: to.map(When::from),
            order: Some(order(limit)),
            ..ListVisits::default()
        })?;
        let found = in_order(Pages::new(call, limit).all(&self.core).await?.items, limit);
        let names = self.core.names().await;
        let found = found.into_iter().filter(|v| q.state.is_some() || v.state != "merged");
        Ok(found.map(|v| VisitReport::new(v, Arc::clone(&names))).collect())
    }

    /// One visit.
    pub async fn visit(&self, id: &str) -> Result<VisitReport> {
        let visit = self.fetch(calls::get_visit(id)).await?;
        Ok(VisitReport::new(visit, self.core.names().await))
    }

    /// A report of every visit as it closes, for as long as you read on (with `zone` only of those that were in it). With
    /// `since` (a time, or `"-2h"`) the stored ones come first, then live ones: none missing, none twice.
    pub fn follow(&self, query: impl Into<FollowQuery>) -> AsyncStream<VisitReport> {
        let (yard, query) = (self.clone(), query.into());
        AsyncStream::new(|out| async move {
            let (since, _) = read_times(query.since, None)?;
            let kind = vehicles_unless(&query.kind)?.map(str::to_owned);
            let (place, stream) = yard.scope(query.place.clone(), query.stream.clone());
            live::follow(yard.core, FollowQuery { place, stream, kind, since, ..query }, out).await
        })
    }

    // ---- events and counts ------------------------------------------------------------------------------------------
    /// What happened in a stretch of time, oldest first.
    pub async fn events(&self, query: impl Into<EventsQuery>) -> Result<Results<Event>> {
        let q = query.into();
        let (from, to) = q.window()?;
        let limit = read_limit(q.limit)?;
        let (place, stream) = self.scope(q.place, q.stream);
        let query = ListEvents {
            place,
            stream,
            visit: q.visit,
            kind: q.kind,
            from_: from.map(When::from),
            to: to.map(When::from),
            order: Some(order(limit)),
            ..ListEvents::default()
        };
        let call = calls::list_events(query, self.core.names().await)?;
        Ok(in_order(Pages::new(call, limit).all(&self.core).await?.items, limit).into_iter().collect())
    }

    /// How many came and left, in all and by the hour (by the day when asked, or when there would be over 1000 hours). Of a
    /// yard narrowed to a stream, the visits that stream saw.
    pub async fn counts(&self, query: impl Into<CountsQuery>) -> Result<Counts> {
        let q = query.into();
        let (from, to) = q.window()?;
        let (from_, to) = (from.map(When::from), to.map(When::from));
        let kind = vehicles_unless(&q.kind)?.map(str::to_owned);
        let (place, stream) = self.scope(q.place, None);
        let (zone, min_s, bucket) = (q.zone, q.min_s, q.bucket);
        let Some(stream) = stream else {
            return self.fetch(calls::get_counts(GetCounts { place, kind, zone, min_s, from_, to, bucket })?).await;
        };
        let (of, wanted) = (Some(stream.clone()), kind.clone());
        let query = ListVisits { stream: of, kind: wanted, zone, min_s, from_, to, ..ListVisits::default() };
        let found = Pages::new(calls::list_visits(query)?, None).all(&self.core).await?;
        let no_data = OutdoorsError::no_data(format!("stream '{stream}' has no data yet"));
        let window = found.start.zip(found.end).ok_or(no_data)?;
        let place = self.one_place(None, Some(&stream)).await?;
        count_visits(&found.items, Some(&place), kind.as_deref(), window, bucket.as_deref())
    }

    // ---- pictures and recordings ------------------------------------------------------------------------------------
    /// A picture: of a stream, the newest or the one nearest to `at`; or of a visit.
    pub async fn picture(&self, query: impl Into<PictureQuery>) -> Result<Picture> {
        let query = query.into();
        query.check()?;
        let PictureQuery { stream, at, visit, when } = query;
        if let Some(visit) = visit {
            return self.fetch(calls::get_visit_picture(&visit, when)).await;
        }
        let at = at.map(|at| at.param("at")).transpose()?.map(When::from);
        let stream = match stream.or_else(|| self.stream.clone()) {
            Some(stream) => stream,
            None => only_stream(self.streams().await?.into_iter().map(|s| s.id).collect())?,
        };
        self.fetch(calls::get_stream_picture(&stream, at)?).await
    }

    /// Writes the history of a stretch of time to a file that [`Replay::open`](crate::Replay::open) reads (gzip when it ends
    /// in `.gz`).
    pub async fn save(&self, path: impl AsRef<Path>, query: impl Into<SaveQuery>) -> Result<Saved> {
        let q = query.into();
        let (from, to) = q.window()?;
        let (mut place, stream) = self.scope(q.place, None);
        if place.is_none() && stream.is_some() {
            place = Some(self.one_place(None, stream.as_deref()).await?);
        }
        let (from, to) = (from.map(When::from), to.map(When::from));
        let ask = SaveAsk { place, from, to, kinds: kinds_or(q.kinds, &LOGGED) };
        live::save(&self.core, &ask, path.as_ref()).await
    }
}

/// The newest ones come first when there is a limit.
fn order(limit: Option<usize>) -> String {
    if limit.is_none() { "asc" } else { "desc" }.to_owned()
}

/// Oldest first.
fn in_order<T>(mut found: Vec<T>, limit: Option<usize>) -> Vec<T> {
    if limit.is_some() {
        found.reverse();
    }
    found
}
