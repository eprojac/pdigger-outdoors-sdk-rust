//! The messages of the unit's live stream and of recordings.

use std::sync::Arc;

use serde_json::Value;

use crate::error::{OutdoorsError, Result};
use crate::json::{Json, Object, Reader, object};
use crate::models::{Alignment, Event, Now, Raw, Stream, Visit};
use crate::text::{self, Names};
use crate::times::DateTime;

/// The kinds the unit's log keeps.
pub(crate) const LOGGED: [&str; 4] = ["visit", "event", "alignment", "stream"];

/// A visit opened, changed, closed, or turned out to be part of another.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct VisitMessage {
    /// The log's number of the message; it only goes up.
    pub id: Option<i64>,
    /// When the unit logged it, in a recording.
    pub time: Option<DateTime>,
    /// `opened`, `updated`, `closed` or `merged`.
    pub change: Option<String>,
    /// The visit.
    pub visit: Arc<Visit>,
    data: Raw,
}

/// Something happened.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct EventMessage {
    /// The log's number of the message; it only goes up.
    pub id: Option<i64>,
    /// When the unit logged it, in a recording.
    pub time: Option<DateTime>,
    /// What happened.
    pub event: Arc<Event>,
}

/// How a place's cameras fit together has changed.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct AlignmentMessage {
    /// The log's number of the message; it only goes up.
    pub id: Option<i64>,
    /// When the unit logged it, in a recording.
    pub time: Option<DateTime>,
    /// How they fit together now.
    pub alignment: Arc<Alignment>,
}

/// A stream came up, went down or changed.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct StreamMessage {
    /// The log's number of the message; it only goes up.
    pub id: Option<i64>,
    /// When the unit logged it, in a recording.
    pub time: Option<DateTime>,
    /// The stream.
    pub stream: Arc<Stream>,
}

/// The newest picture of a place.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct NowMessage {
    /// When the unit sent it, in a recording.
    pub time: Option<DateTime>,
    /// What is there.
    pub now: Arc<Now>,
}

/// The first message of a connection.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct HelloMessage {
    /// Changes whenever the unit starts.
    pub boot: Option<String>,
    /// The newest number of the log then; later messages are newer.
    pub newest_id: Option<i64>,
    /// The unit's time.
    pub unit_time: Option<DateTime>,
    data: Raw,
}

impl HelloMessage {
    /// The unit's opaque token for reconnecting within the same replay window.
    pub(crate) fn replay_scope(&self) -> Option<&str> {
        self.data.0.get("replay_scope")?.text().filter(|token| !token.is_empty())
    }
}

/// The unit's log no longer holds messages that were asked for.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct GapMessage {
    /// When it was found out, in a recording.
    pub time: Option<DateTime>,
    /// How many; none when the unit does not know.
    pub missed: Option<i64>,
    data: Raw,
}

/// The unit ends this connection; the SDK connects again and goes on where it was.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct ByeMessage {
    /// Why, as a code.
    pub reason: Option<String>,
    data: Raw,
}

/// A message of a kind this SDK does not know.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct OtherMessage {
    /// Its kind.
    pub kind: String,
    /// The log's number of the message, if it has one.
    pub id: Option<i64>,
    /// When the unit logged it, in a recording.
    pub time: Option<DateTime>,
    data: Raw,
}

/// A message: `visit`, `event`, `alignment` and `stream` are kept in the unit's log and have its number; `now`, `hello`,
/// `gap` and `bye` are not and have none. A kind this SDK does not know is [`Message::Other`]: nothing is lost.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum Message {
    /// A visit opened, changed, closed, or turned out to be part of another.
    Visit(VisitMessage),
    /// Something happened.
    Event(EventMessage),
    /// How a place's cameras fit together has changed.
    Alignment(AlignmentMessage),
    /// A stream came up, went down or changed.
    Stream(StreamMessage),
    /// The newest picture of a place.
    Now(NowMessage),
    /// The first message of a connection.
    Hello(HelloMessage),
    /// The unit's log no longer holds messages that were asked for.
    Gap(GapMessage),
    /// The unit ends this connection.
    Bye(ByeMessage),
    /// A message of a kind this SDK does not know.
    Other(OtherMessage),
}

impl Message {
    /// Its kind, such as `visit`.
    pub fn kind(&self) -> &str {
        match self {
            Message::Visit(_) => "visit",
            Message::Event(_) => "event",
            Message::Alignment(_) => "alignment",
            Message::Stream(_) => "stream",
            Message::Now(_) => "now",
            Message::Hello(_) => "hello",
            Message::Gap(_) => "gap",
            Message::Bye(_) => "bye",
            Message::Other(m) => &m.kind,
        }
    }

    /// The log's number of the message; it only goes up.
    pub fn id(&self) -> Option<i64> {
        match self {
            Message::Visit(VisitMessage { id, .. })
            | Message::Event(EventMessage { id, .. })
            | Message::Alignment(AlignmentMessage { id, .. })
            | Message::Stream(StreamMessage { id, .. })
            | Message::Other(OtherMessage { id, .. }) => *id,
            _ => None,
        }
    }

    /// When the unit logged it, in a recording; none on the live stream.
    pub fn time(&self) -> Option<DateTime> {
        match self {
            Message::Visit(VisitMessage { time, .. })
            | Message::Event(EventMessage { time, .. })
            | Message::Alignment(AlignmentMessage { time, .. })
            | Message::Stream(StreamMessage { time, .. })
            | Message::Now(NowMessage { time, .. })
            | Message::Gap(GapMessage { time, .. })
            | Message::Other(OtherMessage { time, .. }) => *time,
            Message::Hello(_) | Message::Bye(_) => None,
        }
    }

    pub(crate) fn json(&self) -> &Object {
        match self {
            Message::Event(m) => &m.event.raw.0,
            Message::Alignment(m) => &m.alignment.raw.0,
            Message::Stream(m) => &m.stream.raw.0,
            Message::Now(m) => &m.now.raw.0,
            Message::Visit(VisitMessage { data, .. })
            | Message::Hello(HelloMessage { data, .. })
            | Message::Gap(GapMessage { data, .. })
            | Message::Bye(ByeMessage { data, .. })
            | Message::Other(OtherMessage { data, .. }) => &data.0,
        }
    }

    /// A copy of the JSON object as the unit sent it.
    pub fn data(&self) -> Value {
        self.json().to_value()
    }

    /// The message as a line of a recording holds it.
    pub fn to_value(&self) -> Value {
        line(self.id(), self.time(), self.kind(), self.json()).to_value()
    }

    /// One line of plain English.
    pub fn describe(&self) -> String {
        match self {
            Message::Visit(m) => {
                let change = text::said(&m.change).unwrap_or(&m.visit.state);
                format!("visit {}: {}", text::words(change), text::visit_line(&m.visit))
            }
            Message::Event(m) => m.event.describe(),
            Message::Alignment(m) => format!("alignment: {}", text::alignment_line(&m.alignment)),
            Message::Stream(m) => format!("stream: {}", m.stream.describe()),
            Message::Now(m) => format!("now: {}", text::now_line(&m.now)),
            Message::Hello(m) => {
                let at = m.unit_time.map(|t| format!(" at {}", text::day_time(t))).unwrap_or_default();
                format!("connected{at}")
            }
            Message::Gap(m) => match m.missed {
                None => "messages missed".to_owned(),
                Some(n) => format!("{} missed", text::count(n, "message", "messages")),
            },
            Message::Bye(m) => {
                let why = text::said(&m.reason).map(|reason| format!(" ({})", text::words(reason)));
                format!("connection ended by the unit{}", why.unwrap_or_default())
            }
            Message::Other(m) => text::words(&m.kind),
        }
    }

    /// The typed message; a `decode` error when the data is not what its kind needs.
    pub(crate) fn read(
        kind: &str,
        data: &Json,
        id: Option<i64>,
        time: Option<DateTime>,
        names: &Arc<Names>,
    ) -> Result<Self> {
        let r = Reader::new(data, "message")?;
        Ok(match kind {
            "visit" => {
                let visit = r.o.get("visit").ok_or_else(|| OutdoorsError::decode("message: no 'visit'"))?;
                let visit = Arc::new(Visit::read(visit)?);
                Message::Visit(VisitMessage { id, time, change: r.text("change"), visit, data: Raw(r.o) })
            }
            "event" => Message::Event(EventMessage { id, time, event: Arc::new(Event::read(data, names)?) }),
            "alignment" => {
                Message::Alignment(AlignmentMessage { id, time, alignment: Arc::new(Alignment::read(data)?) })
            }
            "stream" => Message::Stream(StreamMessage { id, time, stream: Arc::new(Stream::read(data)?) }),
            "now" => Message::Now(NowMessage { time, now: Arc::new(Now::read(data, names)?) }),
            "hello" => Message::Hello(HelloMessage {
                boot: r.text("boot"),
                newest_id: r.whole("id"),
                unit_time: r.time("time"),
                data: Raw(r.o),
            }),
            "gap" => Message::Gap(GapMessage { time, missed: r.whole("missed"), data: Raw(r.o) }),
            "bye" => Message::Bye(ByeMessage { reason: r.text("reason"), data: Raw(r.o) }),
            _ => Message::Other(OtherMessage { kind: kind.to_owned(), id, time, data: Raw(r.o) }),
        })
    }
}

/// A line of a recording.
pub(crate) fn line(id: Option<i64>, time: Option<DateTime>, kind: &str, data: &Object) -> Object {
    object([("id", id.into()), ("time", time.into()), ("kind", kind.into()), ("data", data.clone().into())])
}
