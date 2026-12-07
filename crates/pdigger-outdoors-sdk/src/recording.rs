//! Recordings (`om3-record-1`, SDK-DESIGN.md, 7): a header line, then a line for every message, as NDJSON.
//!
//! The unit's `/export` writes them, and so do the SDK's recorder and `save`. A reader skips what it does not understand.

use std::io::Read;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use flate2::bufread::GzDecoder;

use crate::defaults;
use crate::error::{ErrorCode, OutdoorsError, Result};
use crate::json::{self, Json, Reader};
use crate::messages::Message;
use crate::models::{Alignment, Place, Raw, Stream, model};
use crate::settings::{USER_AGENT, without_secrets};
use crate::text::Names;
use crate::times::DateTime;
use crate::transport::{Headers, Request, Response, Transport, within};

/// The name of the format.
pub(crate) const SCHEMA: &str = "om3-record-1";
/// A recording at an address that is silent for this long is not read.
const SILENCE: Duration = Duration::from_secs(30);
/// How often an address may say that the recording is elsewhere.
const REDIRECTS: usize = 20;
/// Of an error reply only so many bytes of the body are read.
const ERROR_BODY: usize = 1 << 20;

model! {
    /// The first line of a recording.
    RecordingHeader(r) {
        /// `om3-record-1`.
        schema: String = r.need_text("schema")?,
        /// The id of the unit it is of.
        unit_id: Option<String> = r.sub("unit").text("id"),
        /// What that unit is called.
        unit_name: Option<String> = r.sub("unit").text("name"),
        /// Changes whenever the unit starts.
        boot: Option<String> = r.text("boot"),
        /// When it was made.
        time: Option<DateTime> = r.time("time"),
        /// The one place it is of; none for all of the unit's.
        place: Option<String> = r.text("place"),
        /// The stretch of time that was asked for (the header's `from`).
        start: Option<DateTime> = r.time("from"),
        /// The stretch of time that was asked for (the header's `to`).
        end: Option<DateTime> = r.time("to"),
        /// The kinds of messages it has.
        kinds: Vec<String> = r.texts("kinds"),
        /// The places there were.
        places: Vec<Place> = r.many("places", Place::read),
        /// The streams there were.
        streams: Vec<Stream> = r.many("streams", Stream::read),
        /// How the places' cameras fitted together when it was made.
        alignments: Vec<Alignment> = r.many("alignments", Alignment::read),
        /// How it was made, in words.
        recorded_from: Option<String> = r.text("recorded_from"),
        /// What else to know about it.
        notes: Option<String> = r.text("notes"),
    }
}

impl RecordingHeader {
    /// What its zones and gates are called.
    pub fn names(&self) -> Names {
        Names::of(&self.places, &self.streams)
    }

    /// The first and the newest data it says of a place (of all without one) or of a stream.
    pub(crate) fn times_of(&self, place: Option<&str>, stream: Option<&str>) -> Vec<DateTime> {
        let of_places = self.places.iter().filter(|p| stream.is_none() && place.is_none_or(|place| p.id == place));
        let of_streams = self.streams.iter().filter(|s| stream == Some(s.id.as_str()));
        let times = of_places.map(|p| [p.start, p.end]).chain(of_streams.map(|s| [s.start, s.end]));
        times.flatten().flatten().collect()
    }
}

/// A recording as read.
#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub struct Recording {
    /// Its first line.
    pub header: Option<RecordingHeader>,
    /// Its messages, in the order of the log.
    pub messages: Vec<Message>,
    /// How many lines were no message.
    pub skipped: usize,
}

impl Recording {
    /// A recording that is in memory already, line by line.
    pub fn of_lines<S: AsRef<str>>(lines: impl IntoIterator<Item = S>) -> Result<Self> {
        Self::read("recording", lines)
    }

    /// A recording that is in memory already, plain or gzip.
    pub fn of_bytes(bytes: &[u8]) -> Result<Self> {
        Self::of("recording", bytes)
    }

    /// The recording in a file, plain or gzip.
    pub(crate) fn of_file(path: &Path) -> Result<Self> {
        let name = path.to_string_lossy();
        let bytes = std::fs::read(path).map_err(|error| OutdoorsError::io(&name, error))?;
        Self::of(&name, &bytes)
    }

    /// The recording at an address, plain or gzip. The address is checked before it is asked (see [`address_fault`]); a
    /// message names it without a user or a password, and without what follows `?` or `#`.
    pub(crate) async fn of_url(url: &str, transport: Arc<dyn Transport>) -> Result<Self> {
        let what = without_secrets(url);
        if let Some(fault) = address_fault(url) {
            return Err(OutdoorsError::invalid("url", fault));
        }
        reqwest::Url::parse(url).map_err(|_| OutdoorsError::invalid("url", format!("not an address: '{what}'")))?;
        let named = |error: OutdoorsError| if error.status.is_none() { error.about(&what) } else { error };
        let bytes = download(url, &*transport).await.map_err(named)?;
        aside(move || Self::of(&what, &bytes)).await
    }

    fn of(what: &str, bytes: &[u8]) -> Result<Self> {
        let unpacked = gunzip(what, bytes)?;
        let bytes = unpacked.as_deref().unwrap_or(bytes);
        Self::read(what, bytes.split(|byte| *byte == b'\n').map(String::from_utf8_lossy))
    }

    fn read<S: AsRef<str>>(what: &str, lines: impl IntoIterator<Item = S>) -> Result<Self> {
        let mut out = Self::default();
        let mut names = Names::none();
        let mut first = true;
        for line in lines {
            let line = line.as_ref().trim_matches([' ', '\t', '\r', '\n', '\u{feff}']);
            if line.is_empty() {
                continue;
            }
            let json = json::parse(line).unwrap_or(Json::Null);
            if std::mem::take(&mut first)
                && let Some(schema) = json.object().and_then(|o| o.get("schema"))
            {
                if schema.text() != Some(SCHEMA) {
                    let words = format!("{what}: not an {SCHEMA} recording (its schema is {})", shown(schema));
                    return Err(OutdoorsError::decode(words));
                }
                let header = RecordingHeader::read(&json)?;
                names = Arc::new(header.names());
                out.header = Some(header);
                continue;
            }
            match line_message(&json, &names) {
                Some(message) => out.messages.push(message),
                None => out.skipped += 1,
            }
        }
        if out.header.is_none() && out.messages.is_empty() {
            let words = format!("{what}: not an {SCHEMA} recording (nothing in it is a message)");
            return Err(OutdoorsError::decode(words));
        }
        Ok(out)
    }

    /// What its zones and gates are called.
    pub fn names(&self) -> Names {
        self.header.as_ref().map(RecordingHeader::names).unwrap_or_default()
    }
}

/// The message of a line; none when the line is none.
pub(crate) fn line_message(line: &Json, names: &Arc<Names>) -> Option<Message> {
    let line = line.object()?;
    let kind = line.get("kind")?.text()?;
    let time = line.get("time").and_then(Json::text).and_then(DateTime::parse);
    Message::read(kind, line.get("data")?, line.get("id").and_then(Json::whole), time, names).ok()
}

/// A JSON value in a few words: a text as JSON, null, true and false as they are, anything else by what it is.
pub(crate) fn shown(value: &Json) -> String {
    match value {
        Json::Null | Json::Flag(_) | Json::Text(_) => value.to_line(),
        Json::Number(_) => "a number".to_owned(),
        Json::List(_) => "an array".to_owned(),
        Json::Object(_) => "an object".to_owned(),
    }
}

/// What these bytes hold when they are gzip (several members too); `None` when they are not. Data that ends inside a
/// member (also inside its head), or that is not gzip where a member should begin, is a `decode` error that names `what`.
fn gunzip(what: &str, bytes: &[u8]) -> Result<Option<Vec<u8>>> {
    if !bytes.starts_with(b"\x1f\x8b") {
        return Ok(None);
    }
    let fault = |why: &str| OutdoorsError::decode(format!("{what}: {why}"));
    let (mut out, mut rest) = (Vec::new(), bytes);
    while !rest.is_empty() {
        if !may_be_gzip(rest) {
            return Err(fault("bad gzip data"));
        }
        let mut member = GzDecoder::new(rest);
        match member.read_to_end(&mut out) {
            Ok(_) => rest = member.into_inner(),
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
                return Err(fault("the gzip data ends early (the file is cut off)"));
            }
            Err(_) => return Err(fault("bad gzip data")),
        }
    }
    Ok(Some(out))
}

/// Whether bytes may begin a gzip member, as far as they go: its two first bytes, its method (deflate), and no flags that
/// gzip does not know.
fn may_be_gzip(head: &[u8]) -> bool {
    head.iter().zip([0x1f, 0x8b, 8]).all(|(byte, want)| *byte == want)
        && head.get(3).is_none_or(|flags| flags & 0xe0 == 0)
}

/// Whether a recording is at an address, not in a file: it begins with `http://` or `https://`, in any case.
pub(crate) fn is_url(source: &str) -> bool {
    ["http://", "https://"]
        .iter()
        .any(|scheme| source.get(..scheme.len()).is_some_and(|head| head.eq_ignore_ascii_case(scheme)))
}

/// What is wrong with the address of a recording, in the words of its error (SDK-DESIGN.md, 7.2); nothing when it is
/// `http(s)` with a host (or an IPv6 address in brackets), maybe a port, and no blank, control character or `\`.
pub(crate) fn address_fault(address: &str) -> Option<String> {
    let rest = address.split_once("://").map_or(address, |(_, rest)| rest);
    let authority = &rest[..rest.find(['/', '?', '#']).unwrap_or(rest.len())];
    if is_url(address) && authority.contains('@') {
        return Some("no user or password in a recording's address".to_owned());
    }
    let bracketed = authority.find(']').filter(|_| authority.starts_with('[')).map(|end| authority.split_at(end + 1));
    let (host, port) = match bracketed.filter(|(_, after)| after.is_empty() || after.starts_with(':')) {
        Some((host, after)) => (host, after.strip_prefix(':')),
        None => authority.split_once(':').map_or((authority, None), |(host, port)| (host, Some(port))),
    };
    let host_ok = match host.strip_prefix('[').and_then(|inner| inner.strip_suffix(']')) {
        Some(inner) => !inner.is_empty() && inner.bytes().all(|byte| byte.is_ascii_hexdigit() || b":.".contains(&byte)),
        None => !host.is_empty() && host.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"._~-".contains(&byte)),
    };
    let digits = |port: &str| port.len() <= 5 && port.bytes().all(|byte| byte.is_ascii_digit());
    let port_ok =
        port.is_none_or(|port| port.is_empty() || (digits(port) && port.parse::<u32>().is_ok_and(|n| n <= 65535)));
    let odd = address.bytes().any(|byte| matches!(byte, b' ' | b'\\' | 0..0x20 | 0x7f));
    (!is_url(address) || odd || !host_ok || !port_ok).then(|| format!("not an address: '{}'", without_secrets(address)))
}

/// What is at an address; a redirect is followed only to another address that [`address_fault`] takes.
async fn download(url: &str, transport: &dyn Transport) -> Result<Bytes> {
    let mut url = url.to_owned();
    for _ in 0..=REDIRECTS {
        let headers: Headers = [("User-Agent", USER_AGENT), ("Accept", "*/*")].into_iter().collect();
        let reply = within(SILENCE, transport.send(Request::new(url.as_str(), headers))).await??;
        match elsewhere(&url, &reply)? {
            Some(next) => url = next,
            None if reply.status < 400 => return reply.body.whole(SILENCE).await,
            None => {
                let (status, retry_after) = (reply.status, reply.headers.get("Retry-After").map(str::to_owned));
                let body = reply.body.first(ERROR_BODY, SILENCE).await.unwrap_or_default();
                return Err(OutdoorsError::from_reply(status, &body, retry_after.as_deref()));
            }
        }
    }
    Err(OutdoorsError::new(ErrorCode::Transport, "too many redirects"))
}

/// Where a reply says that the recording is; a `transport` error when that is no address a recording may be at.
fn elsewhere(url: &str, reply: &Response) -> Result<Option<String>> {
    let moved = matches!(reply.status, 301 | 302 | 303 | 307 | 308);
    let Some(to) = reply.headers.get("Location").filter(|_| moved) else {
        return Ok(None);
    };
    let next = reqwest::Url::parse(url).and_then(|url| url.join(to)).map_or_else(|_| to.to_owned(), String::from);
    match address_fault(&next) {
        Some(fault) => Err(OutdoorsError::new(ErrorCode::Transport, format!("a redirect is not followed: {fault}"))),
        None => Ok(Some(next)),
    }
}

/// A whole recording: a file, or an `http(s)` address, plain or gzip. A file that is something else is a `decode` error.
///
/// It waits until the recording is read, at an address too: in async code use [`read_recording_async`].
pub fn read_recording(source: impl AsRef<Path>) -> Result<Recording> {
    let source = source.as_ref();
    let Some(url) = source.to_str().filter(|source| is_url(source)).map(str::to_owned) else {
        return Recording::of_file(source);
    };
    let transport = defaults::transport()?;
    // a thread of its own: this one may be running a program's async code, which cannot wait for more of it
    let reading = std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
        runtime.block_on(Recording::of_url(&url, transport))
    });
    reading.join().unwrap_or(Err(OutdoorsError::decode("the recording could not be read")))
}

/// A whole recording: a file, or an `http(s)` address, plain or gzip. A file is read, and a recording unpacked and
/// read, on the blocking threads of the tokio runtime, so that its other tasks go on meanwhile.
pub async fn read_recording_async(source: impl AsRef<Path>) -> Result<Recording> {
    let source = source.as_ref();
    match source.to_str().filter(|source| is_url(source)) {
        Some(url) => Recording::of_url(url, defaults::transport()?).await,
        None => {
            let path = source.to_path_buf();
            aside(move || Recording::of_file(&path)).await
        }
    }
}

/// Work that keeps a thread busy: on the blocking threads of the tokio runtime, or in place without one.
pub(crate) async fn aside<T: Send + 'static>(work: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    match tokio::runtime::Handle::try_current() {
        Ok(runtime) => {
            runtime.spawn_blocking(work).await.unwrap_or(Err(OutdoorsError::decode("the recording could not be read")))
        }
        Err(_) => work(),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use futures::future::BoxFuture;
    use serde_json::Value;

    use super::*;
    use crate::transport::Body;

    /// Answers every request with what its function makes, and counts the requests.
    struct Serve<F>(F, AtomicUsize);

    impl<F: Fn() -> Response + Send + Sync + 'static> Transport for Serve<F> {
        fn send(&self, _: Request) -> BoxFuture<'static, Result<Response>> {
            self.1.fetch_add(1, Ordering::SeqCst);
            let reply = (self.0)();
            Box::pin(async move { Ok(reply) })
        }
    }

    /// The shared vectors (`inputs.json`): what is refused before it is asked, and what is asked and read.
    #[tokio::test]
    async fn recording_addresses() {
        let fixtures = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures");
        let inputs: Value =
            serde_json::from_slice(&std::fs::read(format!("{fixtures}/vectors/inputs.json")).unwrap()).unwrap();
        let yard = Bytes::from(std::fs::read(format!("{fixtures}/recordings/yard-synthetic.ndjson")).unwrap());
        let cases = inputs["recording_addresses"].as_array().unwrap();
        assert_eq!(cases.len(), 25);
        for case in cases.iter().map(Some).chain([None]) {
            let source = case.map_or("https://[:::::]/rec", |case| case["source"].as_str().unwrap());
            let yard = yard.clone();
            let serve = Arc::new(Serve(
                move || Response::new(200, Headers::default(), Body::of_bytes(yard.clone())),
                AtomicUsize::new(0),
            ));
            let read = Recording::of_url(source, serve.clone()).await;
            let asked = serve.1.load(Ordering::SeqCst);
            assert!(is_url(source), "{source}");
            // the last one passes the check, but the parser refuses it
            let message = case.map_or(Some("not an address: 'https://[:::::]/rec'"), |case| case["message"].as_str());
            match message {
                Some(message) => {
                    let error = read.unwrap_err();
                    let said = (error.code.as_str(), error.field.as_deref(), error.message.as_str(), asked);
                    assert_eq!(said, ("invalid_param", Some("url"), message, 0), "{source}");
                }
                None => assert_eq!((read.unwrap().messages.is_empty(), asked), (false, 1), "{source}"),
            }
        }
    }

    #[test]
    fn the_same_file_is_read_with_and_without_a_tokio_runtime() {
        use futures::FutureExt;

        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/recordings/yard-synthetic.ndjson");
        let outside = read_recording_async(path).now_or_never().expect("ready without a runtime").unwrap();
        let runtime = tokio::runtime::Builder::new_current_thread().build().unwrap();
        let inside = runtime.block_on(read_recording_async(path)).unwrap();
        assert!(!outside.messages.is_empty());
        assert_eq!(outside.messages, inside.messages);
    }

    #[tokio::test]
    async fn of_an_error_reply_only_the_first_bytes_are_read() {
        let body = || {
            let broken = OutdoorsError::new(ErrorCode::Transport, "the connection broke");
            Body::of_pieces(futures::stream::iter([Ok(Bytes::from(vec![b' '; ERROR_BODY])), Err(broken)]))
        };
        let serve = Arc::new(Serve(move || Response::new(503, Headers::default(), body()), AtomicUsize::new(0)));
        let error = Recording::of_url("http://unit/rec", serve).await.unwrap_err();
        assert_eq!((error.code, error.status, error.message.as_str()), (ErrorCode::NotReady, Some(503), "HTTP 503"));
    }

    #[tokio::test]
    async fn a_broken_error_body_keeps_the_status_and_retry_advice() {
        for (status, expected) in [(404, ErrorCode::NotFound), (503, ErrorCode::NotReady), (200, ErrorCode::Transport)]
        {
            let serve = Arc::new(Serve(
                move || {
                    let broken = OutdoorsError::new(ErrorCode::Transport, "the connection broke");
                    let body =
                        Body::of_pieces(futures::stream::iter([Ok(Bytes::from_static(b"partial")), Err(broken)]));
                    Response::new(status, [("Retry-After", "7")].into_iter().collect(), body)
                },
                AtomicUsize::new(0),
            ));
            let error = Recording::of_url("http://unit/rec", serve).await.unwrap_err();
            assert_eq!(error.code, expected);
            assert_eq!(error.status, (status >= 400).then_some(status));
            assert_eq!(error.retry_ms, (status >= 400).then_some(7000));
        }
    }
}
