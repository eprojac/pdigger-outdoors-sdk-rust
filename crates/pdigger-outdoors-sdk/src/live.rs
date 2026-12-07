//! Live data: streams that resume, history that joins live data without a hole, whole recordings (SDK-DESIGN.md, 4 and 7).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path as FilePath;
use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;

use crate::api::{ExportLog, ListEvents, ListStreamFrames, ListVisits, Live, StreamFrames};
use crate::calls::{self, Fetch, Open, PAGE};
use crate::core::{Core, MAX_WAIT_MS};
use crate::error::{ErrorCode, OutdoorsError, Result};
use crate::history::{Ordered, ended, last_seen, narrowed, version};
use crate::json::{self, Json, Object, object};
use crate::messages::{HelloMessage, LOGGED, Message, line};
use crate::models::{Event, Frame, Now, Page, Visit};
use crate::queries::{FollowQuery, FramesQuery, Kinds, LiveQuery};
use crate::recording::{SCHEMA, line_message, shown};
use crate::report::VisitReport;
use crate::save::{RecordingWriter, Saved};
use crate::sse::{SseEvent, SseParser};
use crate::stream::Emitter;
use crate::text::Names;
use crate::times::{DateTime, When};

/// After a gap, the history is read from this long before the newest data seen.
const REFILL: Duration = Duration::from_secs(600);
/// A visit closes at most this long after it was last seen.
const CLOSES: Duration = Duration::from_secs(60);
/// How many visits are remembered, so that none comes twice.
const REMEMBERED: usize = 100_000;
/// Older than every version of a visit.
const NO_VERSION: (i64, i64) = (-1, -1);
/// A live frame this much older than the last one starts a new timeline (the camera's clock was set back).
const BACK_IN_TIME: Duration = Duration::from_secs(60);
/// The longest line of an export, in bytes.
const LONGEST_LINE: usize = 64 << 20;

// ---- lists ----------------------------------------------------------------------------------------------------------
/// A list, page by page.
pub(crate) struct Pages<T> {
    call: Option<Fetch<Page<T>>>,
    /// Where the next page begins.
    cursor: Option<String>,
    known: HashSet<String>,
    left: Option<usize>,
}

impl<T: Send + 'static> Pages<T> {
    /// The pages of a list, with at most so many items.
    pub(crate) fn new(call: Fetch<Page<T>>, limit: Option<usize>) -> Self {
        Self { call: Some(call), cursor: None, known: HashSet::new(), left: limit }
    }

    /// The next page; none after the last one.
    pub(crate) async fn next(&mut self, core: &Core) -> Result<Option<Page<T>>> {
        let Some(call) = self.call.take() else { return Ok(None) };
        let mut call = call.param("limit", Some(self.left.map_or(PAGE, |left| left.min(PAGE))));
        if let Some(cursor) = self.cursor.take() {
            if !self.known.insert(cursor.clone()) {
                let words = format!("{}: the unit gives the same page again", call.operation);
                return Err(OutdoorsError::decode(words));
            }
            call = call.param("cursor", Some(cursor));
        }
        let mut page = core.fetch(&call).await?;
        if let Some(left) = self.left.as_mut() {
            page.items.truncate(*left);
            *left -= page.items.len();
        }
        self.cursor = page.next.clone().filter(|_| self.left != Some(0));
        self.call = self.cursor.is_some().then_some(call);
        Ok(Some(page))
    }

    /// Every item, and the stretch of time the list is of.
    pub(crate) async fn all(mut self, core: &Core) -> Result<Whole<T>> {
        let mut whole = Whole { items: Vec::new(), start: None, end: None };
        let mut first = true;
        while let Some(page) = self.next(core).await? {
            if std::mem::take(&mut first) {
                (whole.start, whole.end) = (page.start, page.end);
            }
            whole.items.extend(page.items);
        }
        Ok(whole)
    }

    /// Hands out every item.
    pub(crate) async fn emit(mut self, core: &Core, out: &Emitter<T>) -> Result<()> {
        while let Some(page) = self.next(core).await? {
            for item in page.items {
                out.emit(item).await;
            }
        }
        Ok(())
    }
}

/// A whole list.
pub(crate) struct Whole<T> {
    pub(crate) items: Vec<T>,
    /// The stretch of time it is of.
    pub(crate) start: Option<DateTime>,
    pub(crate) end: Option<DateTime>,
}

// ---- event streams --------------------------------------------------------------------------------------------------
/// What happens on an event stream.
pub(crate) enum Step {
    /// The stream was opened.
    Connected,
    /// An event came.
    Event(SseEvent),
}

/// Reads an event stream. An error while it handles a step ends the connection like an error of the stream itself.
pub(crate) trait EventReader: Send {
    /// How the stream is opened, the first time and again.
    fn call(&self) -> Result<Open>;

    fn handle(&mut self, step: Step) -> impl Future<Output = Result<()>> + Send;
}

/// How an event stream is read.
pub(crate) struct EventStream {
    /// The events that every connection has.
    quiet: [&'static str; 2],
    resume: bool,
    max_reconnects: Option<u32>,
}

impl EventStream {
    /// Of messages.
    pub(crate) fn messages(resume: Option<bool>, max_reconnects: Option<u32>) -> Self {
        Self { quiet: ["hello", "bye"], resume: resume.unwrap_or(true), max_reconnects }
    }

    /// Of frames.
    pub(crate) fn frames(resume: Option<bool>, max_reconnects: Option<u32>) -> Self {
        Self { quiet: ["stream", "bye"], resume: resume.unwrap_or(true), max_reconnects }
    }

    /// Reads the stream. The first connection must work; after that the stream is opened again whenever it ends. The waits
    /// grow with every connection in a row that brought neither a sign of life (a comment line) nor an event other than
    /// the quiet ones. A unit that asks to wait over 30 s is not waited for: its error ends the stream.
    pub(crate) async fn read(&self, core: &Core, reader: &mut impl EventReader) -> Result<()> {
        let (mut first, mut failed) = (true, 0);
        loop {
            let error = match self.connection(core, reader, &mut first, &mut failed).await {
                Err(error) if first || !self.resume || !error.is_retryable() || error.retry_ms > Some(MAX_WAIT_MS) => {
                    return Err(error);
                }
                done => done.err(),
            };
            if !self.resume {
                return Ok(());
            }
            if self.max_reconnects.is_some_and(|most| failed >= most) {
                let why = error.as_ref().map(OutdoorsError::to_string);
                let why = why.unwrap_or_else(|| "the unit ends every connection at once".to_owned());
                let words = format!("gave up after {failed} reconnects: {why}");
                let gave_up = OutdoorsError::new(ErrorCode::StreamClosed, words);
                return Err(error.map_or(gave_up.clone(), |error| gave_up.with_source(error)));
            }
            let wait = core.delay(failed, error.as_ref());
            failed += 1;
            if let Some(error) = error {
                log::warn!("the stream broke ({error}); connecting again in {:.2} s", wait.as_secs_f64());
            }
            core.wait(wait).await;
        }
    }

    async fn connection(
        &self,
        core: &Core,
        reader: &mut impl EventReader,
        first: &mut bool,
        failed: &mut u32,
    ) -> Result<()> {
        let mut connection = core.connect(&reader.call()?, *first).await?;
        *first = false;
        reader.handle(Step::Connected).await?;
        let mut parser = SseParser::new();
        let mut done = false;
        while !done {
            let Some(piece) = connection.receive().await? else { break };
            for event in parser.feed(&piece)? {
                if !self.quiet.contains(&event.event.as_str()) {
                    *failed = 0;
                }
                done |= event.event == "bye";
                reader.handle(Step::Event(event)).await?;
            }
            if parser.comments > 0 {
                *failed = 0;
            }
        }
        Ok(())
    }
}

/// The messages or the frames of one connection.
pub(crate) struct OneConnection<T> {
    pub(crate) call: Open,
    pub(crate) read: fn(&SseEvent) -> Option<T>,
    pub(crate) out: Emitter<T>,
}

impl<T: Send> EventReader for OneConnection<T> {
    fn call(&self) -> Result<Open> {
        Ok(self.call.clone())
    }

    async fn handle(&mut self, step: Step) -> Result<()> {
        if let Step::Event(event) = step
            && let Some(item) = (self.read)(&event)
        {
            self.out.emit(item).await;
        }
        Ok(())
    }
}

/// The frame of an event; none when it is of another kind or (with a line in the log) does not decode.
pub(crate) fn read_frame(event: &SseEvent) -> Option<Frame> {
    if event.event != "frame" {
        return None;
    }
    let frame = json::parse(&event.data).map_err(OutdoorsError::decode).and_then(|data| Frame::read(&data));
    frame.inspect_err(|error| log::warn!("a frame was skipped: {error}")).ok()
}

/// The message of an event; none (and a line in the log) when it does not decode.
pub(crate) fn read_event(event: &SseEvent, names: &Arc<Names>) -> Option<Message> {
    let number =
        event.id.as_deref().filter(|id| (1..=18).contains(&id.len()) && LOGGED.contains(&event.event.as_str()));
    let id = number.filter(|id| id.bytes().all(|c| c.is_ascii_digit())).and_then(|id| id.parse().ok());
    let data = json::parse(&event.data).map_err(OutdoorsError::decode);
    let message = data.and_then(|data| Message::read(&event.event, &data, id, None, names));
    message.inspect_err(|error| log::warn!("a '{}' message was skipped: {error}", event.event)).ok()
}

/// The message of an event, without names.
pub(crate) fn read_plain_event(event: &SseEvent) -> Option<Message> {
    read_event(event, &Names::none())
}

/// Things that were seen. When there are too many, the one that was seen the longest ago is forgotten.
struct Seen<T> {
    /// Each with the number of the moment it was seen last.
    known: HashMap<String, (u64, T)>,
    order: BTreeMap<u64, String>,
    next: u64,
}

impl<T> Seen<T> {
    fn new() -> Self {
        Self { known: HashMap::new(), order: BTreeMap::new(), next: 0 }
    }

    fn get(&self, id: &str) -> Option<&T> {
        self.known.get(id).map(|(_, value)| value)
    }

    fn clear(&mut self) {
        self.known.clear();
        self.order.clear();
    }

    /// Remembers a thing that is seen now.
    fn set(&mut self, id: &str, value: T) {
        if let Some((before, _)) = self.known.insert(id.to_owned(), (self.next, value)) {
            self.order.remove(&before);
        }
        self.order.insert(self.next, id.to_owned());
        self.next += 1;
        if self.order.len() > REMEMBERED
            && let Some((_, oldest)) = self.order.pop_first()
        {
            self.known.remove(&oldest);
        }
    }
}

/// Where a reader of the log is, and what it has seen: nothing is handed on twice. `last_id` is the newest message handed
/// on, `top` the highest number the unit told.
struct Cursor {
    last_id: Option<i64>,
    top: Option<i64>,
    replay_scope: Option<String>,
    versions: Seen<(i64, i64)>,
}

impl Cursor {
    /// A reader that goes on after this message.
    fn new(last_id: Option<i64>) -> Self {
        Self { last_id, top: last_id, replay_scope: None, versions: Seen::new() }
    }

    /// Resume the unit’s original time window when a previous hello supplied a scope.
    fn call(&self, ask: LiveQuery) -> Result<Open> {
        let last = self.last_id;
        let since = ask.since.filter(|_| last.is_none() && self.replay_scope.is_none());
        let (place, stream, kinds) = (ask.place, ask.stream, ask.kinds);
        let call = calls::live(Live { place, stream, kinds, since, max_s: None, last_event_id: last })?;
        Ok(call.param("replay_scope", self.replay_scope.clone()))
    }

    /// A connection was made: without stored messages to replay, what comes is newer than the newest then. A log below the
    /// highest number told is another log, whose numbers start over.
    fn hello(&mut self, message: &HelloMessage, replaying: bool) {
        if replaying {
            self.replay_scope = message.replay_scope().map(str::to_owned);
        }
        let Some(newest) = message.newest_id else { return };
        if self.top.is_some_and(|top| newest < top) {
            self.versions.clear();
            if self.last_id.is_some_and(|last| newest < last) {
                self.last_id = Some(newest);
            }
        }
        if self.last_id.is_none() && !replaying {
            self.last_id = Some(newest);
        }
        self.top = Some(newest);
    }

    /// Whether a message was not handed on before.
    fn is_new(&mut self, message: &Message) -> bool {
        if let Some(id) = message.id() {
            if self.last_id.is_some_and(|last| id <= last) {
                return false;
            }
            self.last_id = Some(id);
            self.top = Some(self.top.map_or(id, |top| top.max(id)));
        }
        match message {
            Message::Visit(m) => self.is_newer(&m.visit),
            _ => true,
        }
    }

    /// Whether this is another, later version of a visit than the last one (a unit that sends no `rev` always sends later
    /// ones).
    fn is_newer(&mut self, visit: &Visit) -> bool {
        if visit.rev.is_none() {
            return true;
        }
        let newer = version(visit) > self.versions.get(&visit.id).copied().unwrap_or(NO_VERSION);
        if newer {
            self.versions.set(&visit.id, version(visit));
        }
        newer
    }
}

/// Takes messages.
pub(crate) trait MessageReader: Send {
    fn message(&mut self, message: Message) -> impl Future<Output = Result<()>> + Send;
}

/// Every message, `hello` and `bye` of every connection too, each once.
struct Messages<'a, R> {
    ask: LiveQuery,
    names: Arc<Names>,
    cursor: Cursor,
    reader: &'a mut R,
}

impl<R: MessageReader> EventReader for Messages<'_, R> {
    fn call(&self) -> Result<Open> {
        self.cursor.call(self.ask.clone())
    }

    async fn handle(&mut self, step: Step) -> Result<()> {
        let Step::Event(event) = step else { return Ok(()) };
        let Some(message) = read_event(&event, &self.names) else { return Ok(()) };
        if let Message::Hello(hello) = &message {
            self.cursor.hello(hello, self.ask.since.is_some());
        } else if !self.cursor.is_new(&message) {
            return Ok(());
        }
        self.reader.message(message).await
    }
}

/// Reads every message.
pub(crate) async fn all_messages<R: MessageReader>(
    core: &Core,
    ask: LiveQuery,
    names: Arc<Names>,
    reader: &mut R,
) -> Result<()> {
    let events = EventStream::messages(ask.resume, ask.max_reconnects);
    let cursor = Cursor::new(ask.last_id);
    events.read(core, &mut Messages { ask, names, cursor, reader }).await
}

/// Hands on what is picked from every message.
struct Pick<T, P> {
    pick: P,
    out: Emitter<T>,
}

impl<T: Send, P: Fn(Message) -> Result<Option<T>> + Send> MessageReader for Pick<T, P> {
    async fn message(&mut self, message: Message) -> Result<()> {
        if let Some(item) = (self.pick)(message)? {
            self.out.emit(item).await;
        }
        Ok(())
    }
}

/// The messages of the live stream: `visit`, `event`, `alignment`, `stream`, `now`, `gap`, and kinds not known.
pub(crate) async fn live(core: Arc<Core>, ask: LiveQuery, out: Emitter<Message>) -> Result<()> {
    let names = core.read_names().await.unwrap_or_default();
    let pick = |message| Ok(Some(message).filter(|m| !matches!(m, Message::Hello(_) | Message::Bye(_))));
    all_messages(&core, ask, names, &mut Pick { pick, out }).await
}

/// The newest picture of a place, again and again.
pub(crate) async fn watch(
    core: Arc<Core>,
    place: String,
    kind: Option<String>,
    stream: Option<String>,
    out: Emitter<Now>,
) -> Result<()> {
    let names = core.read_names().await.unwrap_or_default();
    let ask = LiveQuery::new().place(place).kinds("now");
    let pick = |message| match message {
        Message::Now(m) => narrowed(Now::clone(&m.now), kind.as_deref(), stream.as_deref()).map(Some),
        _ => Ok(None),
    };
    all_messages(&core, ask, names, &mut Pick { pick, out }).await
}

// ---- history, then live ---------------------------------------------------------------------------------------------
/// Reports every closed visit once.
struct Follower {
    core: Arc<Core>,
    /// Which visits are followed. The kind is none for all.
    ask: FollowQuery,
    out: Emitter<VisitReport>,
    /// None while the unit does not say.
    names: Option<Arc<Names>>,
    boot: Option<String>,
    log_id: i64,
    newest: Option<DateTime>,
    /// What ended before this is not followed.
    begin: Option<DateTime>,
    seen: Seen<()>,
}

impl Follower {
    /// Whether a closed visit is one of them.
    fn wants(&self, v: &Visit) -> bool {
        let same = |wanted: &Option<String>, is: &Option<String>| wanted.is_none() || wanted == is;
        let seen_by = |stream: &String| v.cameras.is_empty() || v.cameras.iter().any(|c| c.stream == *stream);
        v.state == "closed"
            && same(&self.ask.kind, &v.kind)
            && (v.place.is_none() || same(&self.ask.place, &v.place))
            && self.ask.stream.as_ref().is_none_or(seen_by)
            && self.ask.zone.as_ref().is_none_or(|zone| v.zones.iter().any(|z| z.zone == *zone))
    }

    async fn report(&mut self, visit: Arc<Visit>) {
        self.newest = self.newest.max(Some(last_seen(&visit)));
        if self.wants(&visit) && self.seen.get(&visit.id).is_none() {
            self.seen.set(&visit.id, ());
            self.out.emit(VisitReport::new(visit, self.names.clone().unwrap_or_default())).await;
        }
    }

    /// The stored visits that closed since then, in the order they ended.
    async fn history(&mut self, since: When) -> Result<()> {
        let call = calls::list_visits(ListVisits {
            place: self.ask.place.clone(),
            stream: self.ask.stream.clone(),
            kind: self.ask.kind.clone(),
            state: Some("closed".to_owned()),
            zone: self.ask.zone.clone(),
            from_: Some(since),
            order: Some("asc".to_owned()),
            ..ListVisits::default()
        })?;
        let found = Pages::new(call, None).all(&self.core).await?;
        self.begin = self.begin.or(found.start);
        let mut visits: Vec<Arc<Visit>> = found.items.into_iter().map(Arc::new).collect();
        visits.sort_by(|a, b| ended(a).cmp(&ended(b)));
        for visit in visits {
            self.report(visit).await;
        }
        Ok(())
    }

    /// The log no longer holds what came: the history does.
    async fn refill(&mut self, newest: DateTime) -> Result<()> {
        let since = newest - REFILL;
        self.history(self.begin.map_or(since, |begin| begin.max(since)).into()).await
    }

    /// A connection: the names are read again when the unit has started anew; a log that starts over tells of other visits
    /// under the same ids.
    async fn hello(&mut self, message: &HelloMessage) {
        if let Some(newest) = message.newest_id {
            if newest < self.log_id {
                self.seen.clear();
            }
            self.log_id = newest;
        }
        if self.names.is_none() || self.boot.is_none() || self.boot != message.boot {
            self.boot.clone_from(&message.boot);
            self.names = self.core.read_names().await;
        }
        self.newest = self.newest.or(message.unit_time);
        if self.ask.since.is_none() {
            self.begin = self.begin.or(message.unit_time.map(|t| t - CLOSES));
        }
    }
}

impl MessageReader for Follower {
    async fn message(&mut self, message: Message) -> Result<()> {
        self.log_id = message.id().map_or(self.log_id, |id| id.max(self.log_id));
        match message {
            Message::Hello(hello) => self.hello(&hello).await,
            Message::Visit(m) => self.report(m.visit).await,
            Message::Gap(_) => {
                if let Some(newest) = self.newest {
                    return self.refill(newest).await;
                }
            }
            _ => {}
        }
        Ok(())
    }
}

/// A report of every visit as it closes; with `since` the stored ones first, none missing and none twice.
///
/// The log's newest number is noted before the history is read, and the live stream goes on from that number: what closes
/// while the history is read comes in both, and is reported once.
pub(crate) async fn follow(core: Arc<Core>, ask: FollowQuery, out: Emitter<VisitReport>) -> Result<()> {
    let mut live = LiveQuery::new().kinds("visit");
    live.place.clone_from(&ask.place);
    live.stream.clone_from(&ask.stream);
    live.since.clone_from(&ask.since);
    live.max_reconnects = ask.max_reconnects;
    let mut follower = Follower {
        core: Arc::clone(&core),
        ask,
        out,
        names: None,
        boot: None,
        log_id: 0,
        newest: None,
        begin: None,
        seen: Seen::new(),
    };
    if let Some(since) = live.since.clone() {
        let (place, stream, kinds) = (live.place.clone(), live.stream.clone(), live.kinds.clone());
        match first_hello(&core, &calls::live(Live { place, stream, kinds, ..Live::default() })?).await? {
            None => follower.names = core.read_names().await,
            Some(hello) => {
                follower.hello(&hello).await;
                live.last_id = hello.newest_id;
                follower.newest = None;
            }
        }
        follower.history(since).await?;
    }
    all_messages(&core, live, Names::none(), &mut follower).await
}

/// The first message of a connection, which is closed again; none when it is another one or none comes.
async fn first_hello(core: &Core, call: &Open) -> Result<Option<HelloMessage>> {
    let mut connection = core.connect(call, true).await?;
    let mut parser = SseParser::new();
    loop {
        let events = match connection.receive().await {
            Ok(Some(piece)) => parser.feed(&piece),
            Ok(None) => return Ok(None),
            Err(error) => Err(error),
        };
        match events {
            Ok(events) if events.is_empty() => {}
            Ok(events) => {
                return Ok(events.first().and_then(read_plain_event).and_then(|message| match message {
                    Message::Hello(hello) => Some(hello),
                    _ => None,
                }));
            }
            Err(error) => {
                log::debug!("no hello: {error}");
                return Ok(None);
            }
        }
    }
}

// ---- frames ---------------------------------------------------------------------------------------------------------
/// Hands on every frame of a stream once, in the order of their times.
struct Frames<T> {
    core: Arc<Core>,
    stream: String,
    ask: FramesQuery,
    /// What of a frame is wanted.
    pick: fn(Frame) -> Option<T>,
    out: Emitter<T>,
    newest: Option<DateTime>,
    given: Option<DateTime>,
}

impl<T: Send> Frames<T> {
    async fn history(&mut self, since: When) -> Result<()> {
        let (layers, every) = (self.ask.layers.clone(), self.ask.every);
        let query = ListStreamFrames { from_: Some(since), layers, every, ..ListStreamFrames::default() };
        let mut pages = Pages::new(calls::list_stream_frames(&self.stream, query)?, None);
        while let Some(page) = pages.next(&self.core).await? {
            for frame in page.items {
                self.take(frame).await;
            }
        }
        Ok(())
    }

    /// Takes a frame that is newer than all before.
    async fn take(&mut self, frame: Frame) {
        let time = frame.time;
        if self.newest.is_some_and(|newest| time <= newest) {
            return;
        }
        self.newest = Some(time);
        let due = self
            .given
            .zip(self.ask.every)
            .is_none_or(|(given, every)| time.ms() as f64 >= given.ms() as f64 + every * 1000.0 - 1.0);
        if !due {
            return;
        }
        self.given = Some(time);
        let Some(item) = (self.pick)(frame) else { return };
        self.out.emit(item).await;
    }
}

impl<T: Send> EventReader for Frames<T> {
    fn call(&self) -> Result<Open> {
        Ok(calls::stream_frames(&self.stream, StreamFrames { layers: self.ask.layers.clone(), max_s: None }))
    }

    async fn handle(&mut self, step: Step) -> Result<()> {
        match step {
            Step::Connected => match self.newest.map(When::from).or_else(|| self.ask.since.clone()) {
                Some(since) => self.history(since).await,
                None => Ok(()),
            },
            Step::Event(event) => {
                if let Some(frame) = read_frame(&event) {
                    if self.newest.is_some_and(|newest| frame.time < newest - BACK_IN_TIME) {
                        (self.newest, self.given) = (None, None);
                    }
                    self.take(frame).await;
                }
                Ok(())
            }
        }
    }
}

/// A stream's frames: the stored ones from `since` on, then the live ones; after a break, those in between are read from
/// the history.
pub(crate) async fn frames<T: Send>(
    core: Arc<Core>,
    stream: String,
    ask: FramesQuery,
    pick: fn(Frame) -> Option<T>,
    out: Emitter<T>,
) -> Result<()> {
    let events = EventStream::frames(ask.resume, ask.max_reconnects);
    let since = ask.since.clone();
    let mut reader = Frames { core: Arc::clone(&core), stream, ask, pick, out, newest: None, given: None };
    if let Some(since) = since {
        reader.history(since).await?;
    }
    events.read(&core, &mut reader).await
}

/// The raw packet of a frame.
pub(crate) fn packet(frame: Frame) -> Option<Value> {
    frame.packet()
}

// ---- recordings -----------------------------------------------------------------------------------------------------
/// Takes the lines of an export.
pub(crate) trait LineReader: Send {
    fn line(&mut self, line: String) -> impl Future<Output = Result<()>> + Send;
}

impl LineReader for Emitter<String> {
    async fn line(&mut self, line: String) -> Result<()> {
        self.emit(line).await;
        Ok(())
    }
}

/// Reads the lines of an export as those of a file (SDK-DESIGN.md, 7.5): blanks, line ends and byte order marks at both
/// ends go, blank lines do not count, and a line of over [`LONGEST_LINE`] bytes is a `decode` error.
pub(crate) async fn export_lines(core: &Core, call: &Open, reader: &mut impl LineReader) -> Result<()> {
    let mut connection = core.connect(call, true).await?;
    let mut rest: Vec<u8> = Vec::new();
    while let Some(piece) = connection.receive().await? {
        let mut parts = piece.split(|byte| *byte == b'\n');
        rest.extend_from_slice(parts.next().unwrap_or_default());
        for part in parts {
            let line = std::mem::replace(&mut rest, part.to_vec());
            export_line(reader, &line).await?;
        }
        fits(&rest)?;
    }
    export_line(reader, &rest).await
}

/// Hands a line of an export on, unless it is blank.
async fn export_line(reader: &mut impl LineReader, line: &[u8]) -> Result<()> {
    fits(line)?;
    let line = String::from_utf8_lossy(line);
    let line = line.trim_matches([' ', '\t', '\r', '\n', '\u{feff}']);
    if line.is_empty() { Ok(()) } else { reader.line(line.to_owned()).await }
}

/// A `decode` error when a line of an export is too long.
fn fits(line: &[u8]) -> Result<()> {
    if line.len() <= LONGEST_LINE {
        return Ok(());
    }
    Err(OutdoorsError::decode(format!("exportLog: a line is longer than {LONGEST_LINE} bytes")))
}

/// What is saved.
pub(crate) struct SaveAsk {
    pub(crate) place: Option<String>,
    pub(crate) from: Option<When>,
    pub(crate) to: Option<When>,
    pub(crate) kinds: Kinds,
}

/// Writes the lines of a recording.
struct Saver<'a> {
    core: &'a Core,
    ask: &'a SaveAsk,
    writer: RecordingWriter,
    /// The highest version of every visit in the export.
    logged: Ordered<(i64, i64)>,
    events: HashSet<String>,
    first: bool,
    /// The stretch of time, as the unit worked it out once its header came.
    from: Option<When>,
    to: Option<When>,
}

/// A time the export's header tells, when it is one.
fn told(header: &Object, key: &str) -> Option<When> {
    let text = header.get(key).and_then(Json::text)?;
    DateTime::parse(text).map(|_| When::from(text))
}

impl LineReader for Saver<'_> {
    async fn line(&mut self, text: String) -> Result<()> {
        let line = json_object(&text)?;
        if std::mem::take(&mut self.first) {
            if let Some(schema) = line.get("schema").filter(|schema| schema.text() != Some(SCHEMA)) {
                let words = format!("exportLog: not an {SCHEMA} recording (its schema is {})", shown(schema));
                return Err(OutdoorsError::decode(words));
            }
            let has_schema = line.get("schema").is_some();
            if has_schema {
                self.from = told(&line, "from").or(self.from.take());
                self.to = told(&line, "to").or(self.to.take());
            }
            let header = if has_schema { line.clone() } else { object([("schema", SCHEMA.into())]) };
            self.writer.write(what_there_is(self.core, self.ask.place.as_deref(), header).await?).await?;
            if has_schema {
                return Ok(());
            }
        }
        match line_message(&line.clone().into(), &Names::none()) {
            Some(Message::Visit(m)) => {
                let before = self.logged.get(&m.visit.id).copied().unwrap_or(NO_VERSION);
                self.logged.set(&m.visit.id, before.max(version(&m.visit)));
            }
            Some(Message::Event(m)) => {
                self.events.insert(event_key(&m.event));
            }
            _ => {}
        }
        self.writer.write(line).await
    }
}

impl Saver<'_> {
    /// Writes a visit as it is now, when the export has no version of it, or only older ones.
    async fn as_it_is_now(&mut self, v: &Visit) -> Result<()> {
        let logged = self.logged.get(&v.id);
        if version(v) <= logged.copied().unwrap_or(NO_VERSION) {
            return Ok(());
        }
        let change = match (v.state.as_str(), logged) {
            ("open", Some(_)) => "updated",
            ("open", None) => "opened",
            (state, _) => state,
        };
        let data = object([("change", change.into()), ("visit", v.raw.0.clone().into())]);
        self.writer.write(line(None, Some(last_seen(v)), "visit", &data)).await
    }

    /// The visits of that time as the unit has them now.
    async fn visits(&mut self) -> Result<()> {
        let mut listed: HashSet<String> = HashSet::new();
        for state in [None, Some("merged".to_owned())] {
            let (place, from_, to) = (self.ask.place.clone(), self.from.clone(), self.to.clone());
            let order = Some("asc".to_owned());
            let call = calls::list_visits(ListVisits { place, state, from_, to, order, ..ListVisits::default() })?;
            let mut pages = Pages::new(call, None);
            while let Some(page) = pages.next(self.core).await? {
                // each page is written before the next one is asked for
                for v in page.items {
                    self.as_it_is_now(&v).await?;
                    listed.insert(v.id);
                }
            }
        }
        // those that were open in the log, and now it turns out that they ended before that time
        let missing = |(id, rank): (&str, i64)| (rank == 0 && !listed.contains(id)).then(|| id.to_owned());
        let logged = self.logged.ids().zip(self.logged.values().map(|version| version.1));
        let missing: Vec<String> = logged.filter_map(missing).collect();
        for id in missing {
            match self.core.fetch(&calls::get_visit(&id)).await {
                Ok(v) => self.as_it_is_now(&v).await?,
                Err(error) if error.code == ErrorCode::NotFound => {}
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }

    /// The events of that time that the export lacks.
    async fn events(&mut self) -> Result<()> {
        let (place, from_, to) = (self.ask.place.clone(), self.from.clone(), self.to.clone());
        let order = Some("asc".to_owned());
        let query = ListEvents { place, from_, to, order, ..ListEvents::default() };
        let call = calls::list_events(query, Names::none())?;
        let mut pages = Pages::new(call, None);
        while let Some(page) = pages.next(self.core).await? {
            for e in page.items.iter().filter(|e| !self.events.contains(&event_key(e))) {
                self.writer.write(line(None, Some(e.time), "event", &e.raw.0)).await?;
            }
        }
        Ok(())
    }
}

/// Writes a recording: the unit's export, its header with the places and streams added; then the visits and events of that
/// time as the unit has them now, where the export lacks them (days imported from earlier analysis are not in the unit's
/// log) or has only an older version (a visit that went on after that time).
pub(crate) async fn save(core: &Core, ask: &SaveAsk, path: &FilePath) -> Result<Saved> {
    let (place, from_, to) = (ask.place.clone(), ask.from.clone(), ask.to.clone());
    let export = calls::export_log(ExportLog { place, from_, to, kinds: Some(ask.kinds.clone()) })?;
    let writer = RecordingWriter::open(path, false).await?;
    let (from, to) = (ask.from.clone(), ask.to.clone());
    let mut saver = Saver { core, ask, writer, logged: Ordered::new(), events: HashSet::new(), first: true, from, to };
    let produced = async {
        export_lines(core, &export, &mut saver).await?;
        if saver.first {
            // not one line came
            let header = object([("schema", SCHEMA.into())]);
            saver.writer.write(what_there_is(core, ask.place.as_deref(), header).await?).await?;
        }
        let wanted = |kind: &str| ask.kinds.0.iter().any(|wanted| wanted == kind);
        if wanted("visit") {
            saver.visits().await?;
        }
        if wanted("event") {
            saver.events().await?;
        }
        Ok(())
    }
    .await;
    saver.writer.finish(produced).await
}

/// The header of a recording that the SDK makes itself.
pub(crate) async fn record_header(core: &Core, place: Option<&str>, kinds: &Kinds) -> Result<Object> {
    let root = core.fetch(&calls::get_root()).await?;
    let unit = object([("id", root.unit_id.into()), ("name", root.unit_name.into())]);
    let header = object([
        ("schema", SCHEMA.into()),
        ("unit", unit.into()),
        ("boot", root.boot.into()),
        ("time", root.time.into()),
        ("place", place.into()),
        ("from", Json::Null),
        ("to", Json::Null),
        ("kinds", kinds.0.clone().into()),
    ]);
    let made = format!("recorded from the live stream by {}", core.user_agent());
    Ok(what_there_is(core, place, header).await?.with([("recorded_from", made.into())]))
}

/// The line of a recording for a message of the live stream, which does not say when it was logged: the time it tells of.
pub(crate) fn message_line(message: &Message) -> Object {
    let time = match message {
        Message::Visit(m) => Some(last_seen(&m.visit)),
        Message::Event(m) => Some(m.event.time),
        Message::Alignment(m) => m.alignment.updated,
        Message::Stream(m) => m.stream.state_since,
        Message::Now(m) => m.now.time,
        _ => None,
    };
    line(message.id(), time, message.kind(), message.json())
}

/// A recording's header with the places, streams and alignments that there are.
async fn what_there_is(core: &Core, place: Option<&str>, header: Object) -> Result<Object> {
    let mut places = core.fetch(&calls::list_places()).await?;
    places.retain(|p| place.is_none_or(|place| p.id == place));
    let mut streams = core.fetch(&calls::list_streams(Default::default())).await?;
    streams.retain(|s| place.is_none() || s.place.as_deref() == place);
    let mut alignments: Vec<Json> = Vec::new();
    for p in &places {
        match core.fetch(&calls::get_alignment(&p.id)).await {
            Ok(alignment) => alignments.push(alignment.raw.0.into()),
            Err(error) => log::debug!("no alignment of {}: {error}", p.id),
        }
    }
    let places: Vec<Json> = places.into_iter().map(|p| p.raw.0.into()).collect();
    let streams: Vec<Json> = streams.into_iter().map(|s| s.raw.0.into()).collect();
    Ok(header.with([("places", places.into()), ("streams", streams.into()), ("alignments", alignments.into())]))
}

/// The JSON object of a line.
fn json_object(text: &str) -> Result<Object> {
    let line = json::parse(text);
    let line = line.map_err(|words| OutdoorsError::decode(format!("exportLog: a line is not JSON ({words})")))?;
    line.object().cloned().ok_or_else(|| OutdoorsError::decode("exportLog: a line is not a JSON object"))
}

/// What tells an event from the others (SDK-DESIGN.md, 7.5): its id when that is not empty, else its time, kind, place,
/// stream and visit; the two kinds of keys never meet.
fn event_key(e: &Event) -> String {
    match e.id.as_deref().filter(|id| !id.is_empty()) {
        Some(id) => format!("id:{id}"),
        None => format!("no id:{}\0{}\0{:?}\0{:?}\0{:?}", e.time, e.kind, e.place, e.stream, e.visit),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn hello(newest_id: Option<i64>) -> HelloMessage {
        let read = Message::read("hello", &Json::from(&json!({"id": newest_id})), None, None, &Names::none()).unwrap();
        let Message::Hello(hello) = read else { panic!() };
        hello
    }

    fn visit(id: &str, rev: Option<i64>) -> Visit {
        Visit::from_value(&json!({"id": id, "state": "closed", "start": "2026-12-03T05:31:20Z", "rev": rev})).unwrap()
    }

    #[test]
    fn the_oldest_visits_are_forgotten() {
        assert_eq!(REMEMBERED, 100_000);
        let mut seen = Seen::new();
        (0..=REMEMBERED).for_each(|n| seen.set(&n.to_string(), n));
        assert_eq!([seen.get("0"), seen.get("1"), seen.get("2")], [None, Some(&1), Some(&2)]);
        // one that is seen again is the newest
        seen.set("1", 7);
        seen.set("more", 8);
        assert_eq!([seen.get("1"), seen.get("2"), seen.get("3")], [Some(&7), None, Some(&3)]);
        assert_eq!((seen.known.len(), seen.order.len()), (REMEMBERED, REMEMBERED));
        seen.clear();
        assert_eq!((seen.known.len(), seen.order.len()), (0, 0));
    }

    #[test]
    fn what_tells_an_event_from_the_others() {
        let event = |given: serde_json::Value| {
            let mut fields = json!({"time": "2026-12-03T06:00:00Z", "kind": "stopped", "place": "p"});
            fields.as_object_mut().unwrap().extend(given.as_object().unwrap().clone());
            event_key(&Event::from_value(&fields).unwrap())
        };
        assert_eq!(event(json!({"id": "7"})), "id:7");
        assert_eq!(event(json!({"id": 7})), event(json!({"id": "7"})));
        let without = [json!({"id": ""}), json!({"stream": "cam-a"}), json!({"visit": "None"}), json!({"visit": null})];
        let keys: HashSet<String> = without.into_iter().map(event).collect();
        assert_eq!(keys.len(), 3, "{keys:?}");
        assert!(keys.iter().all(|key| key.starts_with("no id:")), "{keys:?}");
    }

    #[test]
    fn where_a_reader_of_the_log_is() {
        let mut cursor = Cursor::new(None);
        cursor.hello(&hello(None), false);
        cursor.hello(&hello(Some(5)), true);
        assert_eq!(cursor.last_id, None);
        cursor.hello(&hello(Some(5)), false);
        assert_eq!(cursor.last_id, Some(5));
        cursor.hello(&hello(None), false);
        cursor.hello(&hello(Some(9)), false);
        assert_eq!(cursor.last_id, Some(5));
        // versions: each once, and only later ones
        let newer = |cursor: &mut Cursor, rev| cursor.is_newer(&visit("v", rev));
        assert_eq!(
            [Some(1), Some(1), Some(3), Some(2), None, None].map(|rev| newer(&mut cursor, rev)),
            [true, false, true, false, true, true]
        );
        // a log below the highest number told is another log, also above the newest message given
        cursor.hello(&hello(Some(6)), false);
        assert_eq!((cursor.last_id, newer(&mut cursor, Some(1))), (Some(5), true));
        // a log that is behind its reader starts over
        cursor.hello(&hello(Some(4)), false);
        assert_eq!((cursor.last_id, newer(&mut cursor, Some(1))), (Some(4), true));
    }
}
