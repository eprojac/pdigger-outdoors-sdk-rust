//! Advanced mode: an async client for everything the unit's API gives (SDK-DESIGN.md, sections 3 and 4).

use std::fmt;
use std::path::Path as FilePath;
use std::sync::Arc;
use std::time::Duration;

use crate::api::{Api, ExportLog, GetVisitPath, ListEvents, ListVisits};
use crate::calls;
use crate::core::Core;
use crate::error::{ErrorCode, OutdoorsError, Result};
use crate::live::{self, Pages, SaveAsk, export_lines};
use crate::messages::{LOGGED, Message};
use crate::models::{Event, Now, Path, Visit};
use crate::queries::{
    EventPages, ExportQuery, FollowQuery, Kinds, LiveQuery, RecordQuery, VisitPages, WaitQuery, WatchQuery, kinds_or,
    read_kind, read_limit, read_times,
};
use crate::report::VisitReport;
use crate::save::{RecordingWriter, Saved};
use crate::settings::ClientOptions;
use crate::stream::AsyncStream;
use crate::streams::Streams;
use crate::text::Names;

/// What a live stream can be asked for.
const MESSAGE_KINDS: [&str; 5] = ["visit", "event", "alignment", "stream", "now"];

/// What some work gives; none when it takes longer. With no time at all it is not even begun.
async fn limited<T>(time: Duration, work: impl Future<Output = T>) -> Option<T> {
    if time.is_zero() { None } else { tokio::time::timeout(time, work).await.ok() }
}

/// A connection to a unit. Clones share it.
///
/// ```no_run
/// # async fn example() -> pdigger_outdoors_sdk::Result<()> {
/// use pdigger_outdoors_sdk::{LiveQuery, OutdoorsClient};
///
/// let unit = OutdoorsClient::new(())?;
/// println!("{}", unit.api.get_root().await?.describe());
/// let mut messages = unit.live(LiveQuery::new().since("-1h"));
/// while let Some(message) = messages.next().await {
///     println!("{}", message?.describe());
/// }
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
pub struct OutdoorsClient {
    core: Arc<Core>,
    /// One method per operation of the API.
    pub api: Api,
    /// What single cameras and recordings see.
    pub streams: Streams,
}

impl fmt::Debug for OutdoorsClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "OutdoorsClient({})", self.url())
    }
}

/// What [`OutdoorsClient::wait_for`] waits for: a kind of message (`"visit"`), a kind of event (`"stopped"`), or a message
/// that fits ([`What::fits`]).
pub struct What(Wanted);

enum Wanted {
    Kind(String),
    Fits(Box<dyn Fn(&Message) -> bool + Send + Sync>),
}

impl What {
    /// A message of which this is true.
    pub fn fits(fits: impl Fn(&Message) -> bool + Send + Sync + 'static) -> Self {
        Self(Wanted::Fits(Box::new(fits)))
    }

    /// What is asked for then, unless it is said.
    fn kinds(&self) -> Option<Kinds> {
        match &self.0 {
            Wanted::Kind(kind) if MESSAGE_KINDS.contains(&kind.as_str()) => Some(kind.as_str().into()),
            Wanted::Kind(_) => Some("event".into()),
            Wanted::Fits(_) => None,
        }
    }

    fn is(&self, message: &Message) -> bool {
        match (&self.0, message) {
            (Wanted::Kind(kind), _) if MESSAGE_KINDS.contains(&kind.as_str()) => message.kind() == kind,
            (Wanted::Kind(kind), Message::Event(m)) => m.event.kind == *kind,
            (Wanted::Kind(_), _) => false,
            (Wanted::Fits(fits), _) => fits(message),
        }
    }
}

impl fmt::Display for What {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.0 {
            Wanted::Kind(kind) if MESSAGE_KINDS.contains(&kind.as_str()) => write!(f, "a {kind} message"),
            Wanted::Kind(kind) => write!(f, "a '{kind}' event"),
            Wanted::Fits(_) => f.write_str("a message that fits"),
        }
    }
}

impl From<&str> for What {
    fn from(kind: &str) -> Self {
        Self(Wanted::Kind(kind.to_owned()))
    }
}

impl From<String> for What {
    fn from(kind: String) -> Self {
        Self(Wanted::Kind(kind))
    }
}

impl OutdoorsClient {
    /// A client of the unit at an address (`()`: the usual one), or with other [`ClientOptions`]. Nothing is sent yet.
    pub fn new(options: impl Into<ClientOptions>) -> Result<Self> {
        let core = options.into().connect()?;
        Ok(Self { api: Api::new(&core), streams: Streams::new(&core), core })
    }

    /// The unit's address.
    pub fn url(&self) -> &str {
        &self.core.url
    }

    /// Nothing more is sent, by clones of this client neither; what is open stays open until it is dropped.
    pub fn close(&self) {
        self.core.close();
    }

    /// What zones and gates are called (read once; empty while the unit does not say).
    pub async fn names(&self) -> Arc<Names> {
        self.core.names().await
    }

    // ---- live -------------------------------------------------------------------------------------------------------
    /// The unit's messages as they come: visits, events, alignments, stream states, and `now` pictures.
    ///
    /// With `since` (or `last_id`, the number of the last message you have) the stored ones come first. When the connection
    /// ends it is opened again where it was: none is missing and none comes twice. [`Message::Gap`] says that the unit's log
    /// no longer holds what was asked for.
    pub fn live(&self, query: impl Into<LiveQuery>) -> AsyncStream<Message> {
        let (core, query) = (Arc::clone(&self.core), query.into());
        AsyncStream::new(|out| async move {
            let (since, _) = read_times(query.since, None)?;
            live::live(core, LiveQuery { since, ..query }, out).await
        })
    }

    /// A report of every visit as it closes (with `zone` only of those that were in it); with `since` the stored ones first,
    /// none missing and none twice.
    pub fn follow(&self, query: impl Into<FollowQuery>) -> AsyncStream<VisitReport> {
        let (core, query) = (Arc::clone(&self.core), query.into());
        AsyncStream::new(|out| async move {
            let kind = read_kind(query.kind.as_deref())?.map(str::to_owned);
            let (since, _) = read_times(query.since, None)?;
            live::follow(core, FollowQuery { kind, since, ..query }, out).await
        })
    }

    /// What is at a place, about once a second.
    pub fn watch(&self, place: &str, query: impl Into<WatchQuery>) -> AsyncStream<Now> {
        let (core, place, WatchQuery { kind, stream }) = (Arc::clone(&self.core), place.to_owned(), query.into());
        AsyncStream::new(|out| async move {
            let kind = read_kind(kind.as_deref())?.map(str::to_owned);
            live::watch(core, place, kind, stream, out).await
        })
    }

    /// The first message that fits. With `timeout`, a `timeout` error when none came for so long.
    ///
    /// ```no_run
    /// # async fn example(unit: pdigger_outdoors_sdk::OutdoorsClient) -> pdigger_outdoors_sdk::Result<()> {
    /// use std::time::Duration;
    /// use pdigger_outdoors_sdk::{Message, WaitQuery, What};
    ///
    /// let stopped = unit.wait_for("stopped", ()).await?;
    /// let truck = What::fits(|m| matches!(m, Message::Visit(m) if m.visit.type_.as_deref() == Some("semi_trailer")));
    /// let truck = unit.wait_for(truck, WaitQuery::new().timeout(Duration::from_secs(60))).await?;
    /// # Ok(())
    /// # }
    /// ```
    pub async fn wait_for(&self, what: impl Into<What>, query: impl Into<WaitQuery>) -> Result<Message> {
        let (what, WaitQuery { place, stream, kinds, since, timeout }) = (what.into(), query.into());
        let kinds = kinds.filter(|kinds| !kinds.0.is_empty()).or(what.kinds());
        let mut messages = self.live(LiveQuery { place, stream, kinds, since, ..LiveQuery::default() });
        let ended = OutdoorsError::new(ErrorCode::StreamClosed, "the live stream has ended");
        let first = async {
            loop {
                let message = messages.next().await.unwrap_or(Err(ended.clone()))?;
                if what.is(&message) {
                    return Ok(message);
                }
            }
        };
        let Some(timeout) = timeout else { return first.await };
        let words = format!("waited {} s for {what}", timeout.as_secs_f64());
        let late = OutdoorsError::new(ErrorCode::Timeout, words);
        limited(timeout, first).await.unwrap_or(Err(late))
    }

    // ---- history ----------------------------------------------------------------------------------------------------
    /// The visits of the unit's history, page by page.
    pub fn visits(&self, query: impl Into<VisitPages>) -> AsyncStream<Visit> {
        let (core, q) = (Arc::clone(&self.core), query.into());
        AsyncStream::new(|out| async move {
            let (from_, to) = read_times(q.since, q.until)?;
            let call = calls::list_visits(ListVisits {
                place: q.place,
                stream: q.stream,
                kind: read_kind(q.kind.as_deref())?.map(str::to_owned),
                type_: q.type_,
                load: q.load,
                state: q.state,
                zone: q.zone,
                complete: q.complete,
                min_s: q.min_s,
                from_,
                to,
                order: q.order,
                ..ListVisits::default()
            });
            Pages::new(call?, read_limit(q.limit)?).emit(&core, &out).await
        })
    }

    /// The events of the unit's history, page by page.
    pub fn events(&self, query: impl Into<EventPages>) -> AsyncStream<Event> {
        let (core, q) = (Arc::clone(&self.core), query.into());
        AsyncStream::new(|out| async move {
            let limit = read_limit(q.limit)?;
            let (from_, to) = read_times(q.since, q.until)?;
            let query = ListEvents {
                place: q.place,
                stream: q.stream,
                visit: q.visit,
                kind: q.kind,
                from_,
                to,
                order: q.order,
                ..ListEvents::default()
            };
            let call = calls::list_events(query, core.read_names().await.unwrap_or_default())?;
            Pages::new(call, limit).emit(&core, &out).await
        })
    }

    /// The way a visit's object took.
    pub async fn path(&self, visit: &str, query: impl Into<GetVisitPath>) -> Result<Path> {
        self.api.get_visit_path(visit, query).await
    }

    /// The lines of the unit's own recording (`om3-record-1`). [`save`](Self::save) writes one that is complete by itself.
    pub fn export(&self, query: impl Into<ExportQuery>) -> AsyncStream<String> {
        let (core, ExportQuery { place, since, until, kinds }) = (Arc::clone(&self.core), query.into());
        let call =
            read_times(since, until).and_then(|(from_, to)| calls::export_log(ExportLog { place, from_, to, kinds }));
        AsyncStream::new(|mut out| async move { export_lines(&core, &call?, &mut out).await })
    }

    // ---- recordings -------------------------------------------------------------------------------------------------
    /// Writes the history of a stretch of time to a file that [`Replay::open`](crate::Replay::open) reads (gzip when it ends
    /// in `.gz`).
    pub async fn save(&self, path: impl AsRef<FilePath>, query: impl Into<ExportQuery>) -> Result<Saved> {
        let ExportQuery { place, since, until, kinds } = query.into();
        let (from, to) = read_times(since, until)?;
        let ask = SaveAsk { place, from, to, kinds: kinds_or(kinds, &LOGGED) };
        live::save(&self.core, &ask, path.as_ref()).await
    }

    /// Writes the live messages to a file as they come, `now` pictures too: for some `seconds`, until there are that many
    /// `messages`, or until the future is dropped. What is written stays readable; but a `.gz` file that is not ended (the
    /// process was killed, the power failed) can only be rescued with `gzip -dc`.
    pub async fn record(&self, path: impl AsRef<FilePath>, query: impl Into<RecordQuery>) -> Result<Saved> {
        let RecordQuery { seconds, messages, place, stream, kinds, since } = query.into();
        let kinds = kinds_or(kinds, &MESSAGE_KINDS);
        let (since, _) = read_times(since, None)?;
        let header = live::record_header(&self.core, place.as_deref(), &kinds).await?;
        let mut writer = RecordingWriter::open(path.as_ref(), true).await?;
        writer.write(header).await?;
        let mut live = self.live(LiveQuery { place, stream, kinds: Some(kinds), since, ..LiveQuery::default() });
        let mut left = messages;
        let written = async {
            while left != Some(0)
                && let Some(message) = live.next().await.transpose()?
            {
                writer.write(live::message_line(&message)).await?;
                left = left.map(|left| left - 1);
            }
            Ok::<(), OutdoorsError>(())
        };
        let produced = match seconds {
            Some(seconds) => limited(seconds, written).await.unwrap_or(Ok(())),
            None => written.await,
        };
        writer.finish(produced).await
    }
}
