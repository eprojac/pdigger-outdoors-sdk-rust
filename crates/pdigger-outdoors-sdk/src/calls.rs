//! The API's operations as calls: the path, the parameters, and how the reply is read (SDK-DESIGN.md, 3.3).
//!
//! A call does nothing by itself; the client's core sends it.

use std::collections::BTreeMap;
use std::fmt::Write;
use std::path::Path as FilePath;
use std::sync::Arc;

use bytes::Bytes;
use serde_json::{Value, json};

use crate::api::{
    ExportLog, GetCounts, GetFrame, GetNow, ListEvents, ListStreamFrames, ListStreams, ListVisits, Live, StreamFrames,
};
use crate::error::{OutdoorsError, Result};
use crate::json::{self, Json};
use crate::models::{Alignment, Counts, Event, Frame, Health, Metric, Now, Page, Path, Place, Root, Stream, Visit};
use crate::queries::Kinds;
use crate::text::{Names, describe_picture};
use crate::times::{DateTime, When};
use crate::transport::Headers;

/// Where the API is.
pub(crate) const BASE: &str = "/api/v3";
/// The largest page the API gives.
pub(crate) const PAGE: usize = 200;

/// The type of most replies.
pub(crate) const JSON: &str = "application/json";
const JPEG: &str = "image/jpeg";
const EVENTS: &str = "text/event-stream";

/// An HTTP reply, whole.
pub(crate) struct Reply {
    pub(crate) status: u16,
    pub(crate) headers: Headers,
    pub(crate) content: Bytes,
}

/// A picture (JPEG).
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Picture {
    /// The file.
    pub jpeg: Bytes,
    /// When it was taken; none when the unit does not say.
    pub time: Option<DateTime>,
    /// The stream, or the visit and the moment.
    pub source: String,
}

impl Picture {
    /// One line of plain English.
    pub fn describe(&self) -> String {
        describe_picture(&self.source, self.time, self.jpeg.len())
    }

    /// The same as data, without the picture itself.
    pub fn to_value(&self) -> Value {
        json!({"source": self.source, "time": self.time.map(|t| t.to_string()), "bytes": self.jpeg.len()})
    }

    /// Writes the picture to a file.
    pub fn save(&self, path: impl AsRef<FilePath>) -> Result<()> {
        let path = path.as_ref();
        std::fs::write(path, &self.jpeg).map_err(|error| OutdoorsError::io(&path.to_string_lossy(), error))
    }
}

/// The unit's metrics: as it sent them, and read.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Metrics {
    /// As it sent them.
    pub text: String,
    /// Line by line.
    pub items: Vec<Metric>,
}

/// How a reply is read.
pub(crate) type Reading<T> = Arc<dyn Fn(&Reply) -> Result<T> + Send + Sync>;

/// One request. `R` is how its reply is read.
#[derive(Clone)]
pub(crate) struct Call<R> {
    pub(crate) operation: &'static str,
    path: String,
    params: Vec<(&'static str, String)>,
    pub(crate) last_event_id: Option<i64>,
    pub(crate) accept: &'static str,
    read: R,
}

/// A request whose reply is read as a whole.
pub(crate) type Fetch<T> = Call<Reading<T>>;
/// A request that opens a stream.
pub(crate) type Open = Call<()>;

impl<T: 'static> Fetch<T> {
    /// A call whose reply is read like this.
    fn of(
        operation: &'static str,
        path: String,
        accept: &'static str,
        read: impl Fn(&Reply) -> Result<T> + Send + Sync + 'static,
    ) -> Self {
        Self::new(operation, path, accept, Arc::new(read))
    }

    /// A call whose reply is JSON.
    fn get(operation: &'static str, path: String, read: impl Fn(&Json) -> Result<T> + Send + Sync + 'static) -> Self {
        let not_json = move |words| OutdoorsError::decode(format!("{operation}: the reply is not JSON ({words})"));
        Self::of(operation, path, JSON, move |reply| read(&json::parse_bytes(&reply.content).map_err(not_json)?))
    }

    pub(crate) fn read(&self, reply: &Reply) -> Result<T> {
        (self.read)(reply)
    }
}

impl<R> Call<R> {
    fn new(operation: &'static str, path: String, accept: &'static str, read: R) -> Self {
        Self { operation, path, params: Vec::new(), last_event_id: None, accept, read }
    }

    /// The same call with a parameter, when there is a value for it.
    pub(crate) fn param(mut self, name: &'static str, value: Option<impl Into<Param>>) -> Self {
        if let Some(value) = value {
            self.params.retain(|(known, _)| *known != name);
            self.params.push((name, value.into().0));
        }
        self
    }

    /// The same call with a time as a parameter, when there is one.
    fn time(self, name: &'static str, value: Option<When>) -> Result<Self> {
        let text = value.map(|value| value.param(name)).transpose()?;
        Ok(self.param(name, text))
    }

    /// The path and the query.
    pub(crate) fn target(&self) -> String {
        let mut out = format!("{BASE}{}", self.path);
        for (i, (name, value)) in self.params.iter().enumerate() {
            out.push(if i == 0 { '?' } else { '&' });
            out.push_str(name);
            out.push('=');
            out.push_str(&encoded(value));
        }
        out
    }
}

/// A parameter as it is sent.
pub(crate) struct Param(String);

impl From<String> for Param {
    fn from(text: String) -> Self {
        Self(text)
    }
}

impl From<bool> for Param {
    fn from(flag: bool) -> Self {
        Self(flag.to_string())
    }
}

impl From<usize> for Param {
    fn from(number: usize) -> Self {
        Self(number.to_string())
    }
}

impl From<u64> for Param {
    fn from(number: u64) -> Self {
        Self(number.to_string())
    }
}

/// As short as possible: `2.0` is `2`, `0.4` is `0.4`.
impl From<f64> for Param {
    fn from(number: f64) -> Self {
        Self(number.to_string())
    }
}

impl From<Kinds> for Param {
    fn from(kinds: Kinds) -> Self {
        Self(kinds.0.join(","))
    }
}

/// Percent-encoded, `/` too.
fn encoded(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => out.push(char::from(byte)),
            _ => write!(out, "%{byte:02X}").unwrap_or_default(),
        }
    }
    out
}

fn items<T: 'static>(read: fn(&Json) -> Result<T>) -> impl Fn(&Json) -> Result<Vec<T>> {
    move |data| Ok(Page::read(data, read)?.items)
}

fn page<T: 'static>(read: fn(&Json) -> Result<T>) -> impl Fn(&Json) -> Result<Page<T>> {
    move |data| Page::read(data, read)
}

// ---- the operations -------------------------------------------------------------------------------------------------
pub(crate) fn get_root() -> Fetch<Root> {
    Fetch::get("getRoot", "/".to_owned(), Root::read)
}

pub(crate) fn get_open_api() -> Fetch<Value> {
    let object = |data: &Json| match data {
        Json::Object(object) => Ok(object.to_value()),
        _ => Err(OutdoorsError::decode("getOpenApi: not a JSON object")),
    };
    Fetch::get("getOpenApi", "/openapi.json".to_owned(), object)
}

pub(crate) fn get_health() -> Fetch<Health> {
    Fetch::get("getHealth", "/health".to_owned(), Health::read)
}

pub(crate) fn get_metrics() -> Fetch<Metrics> {
    let read = |reply: &Reply| Ok(read_metrics(&String::from_utf8_lossy(&reply.content)));
    Fetch::of("getMetrics", "/metrics".to_owned(), "text/plain", read)
}

pub(crate) fn list_streams(q: ListStreams) -> Fetch<Vec<Stream>> {
    Fetch::get("listStreams", "/streams".to_owned(), items(Stream::read)).param("place", q.place).param("kind", q.kind)
}

pub(crate) fn get_stream(stream: &str) -> Fetch<Stream> {
    Fetch::get("getStream", format!("/streams/{}", encoded(stream)), Stream::read)
}

pub(crate) fn list_stream_frames(stream: &str, q: ListStreamFrames) -> Result<Fetch<Page<Frame>>> {
    Ok(Fetch::get("listStreamFrames", format!("/streams/{}/frames", encoded(stream)), page(Frame::read))
        .time("from", q.from_)?
        .time("to", q.to)?
        .param("limit", q.limit)
        .param("cursor", q.cursor)
        .param("layers", q.layers)
        .param("every", q.every))
}

pub(crate) fn get_frame(stream: &str, q: GetFrame) -> Fetch<Frame> {
    let g = q.g.map_or("latest".to_owned(), |g| g.to_string());
    Fetch::get("getFrame", format!("/streams/{}/frames/{g}", encoded(stream)), Frame::read).param("layers", q.layers)
}

pub(crate) fn stream_frames(stream: &str, q: StreamFrames) -> Open {
    Open::new("streamFrames", format!("/streams/{}/live", encoded(stream)), EVENTS, ())
        .param("layers", q.layers)
        .param("max_s", q.max_s)
}

pub(crate) fn get_stream_picture(stream: &str, at: Option<When>) -> Result<Fetch<Picture>> {
    let (path, source) = (format!("/streams/{}/picture", encoded(stream)), stream.to_owned());
    Fetch::of("getStreamPicture", path, JPEG, move |reply| picture(reply, &source)).time("at", at)
}

pub(crate) fn list_places() -> Fetch<Vec<Place>> {
    Fetch::get("listPlaces", "/places".to_owned(), items(Place::read))
}

pub(crate) fn get_place(place: &str) -> Fetch<Place> {
    Fetch::get("getPlace", format!("/places/{}", encoded(place)), Place::read)
}

pub(crate) fn get_now(place: &str, q: GetNow, names: Arc<Names>) -> Result<Fetch<Now>> {
    let read = move |data: &Json| Now::read(data, &names);
    Ok(Fetch::get("getNow", format!("/places/{}/now", encoded(place)), read).time("at", q.at)?.param("kind", q.kind))
}

pub(crate) fn get_alignment(place: &str) -> Fetch<Alignment> {
    Fetch::get("getAlignment", format!("/places/{}/alignment", encoded(place)), Alignment::read)
}

pub(crate) fn list_visits(q: ListVisits) -> Result<Fetch<Page<Visit>>> {
    Ok(Fetch::get("listVisits", "/visits".to_owned(), page(Visit::read))
        .param("place", q.place)
        .param("stream", q.stream)
        .param("kind", q.kind)
        .param("type", q.type_)
        .param("load", q.load)
        .param("state", q.state)
        .param("zone", q.zone)
        .param("complete", q.complete)
        .param("min_s", q.min_s)
        .time("from", q.from_)?
        .time("to", q.to)?
        .param("order", q.order)
        .param("limit", q.limit)
        .param("cursor", q.cursor))
}

pub(crate) fn get_visit(visit: &str) -> Fetch<Visit> {
    Fetch::get("getVisit", format!("/visits/{}", encoded(visit)), Visit::read)
}

pub(crate) fn get_visit_path(visit: &str, step: Option<f64>) -> Fetch<Path> {
    Fetch::get("getVisitPath", format!("/visits/{}/path", encoded(visit)), Path::read).param("step", step)
}

pub(crate) fn get_visit_picture(visit: &str, when: Option<String>) -> Fetch<Picture> {
    let moment = match when.as_deref() {
        None | Some("best") => "best view",
        Some("arrived") => "as it came",
        Some("left") => "as it left",
        Some(other) => other,
    };
    let (path, source) = (format!("/visits/{}/picture", encoded(visit)), format!("{visit} ({moment})"));
    Fetch::of("getVisitPicture", path, JPEG, move |reply| picture(reply, &source)).param("when", when)
}

pub(crate) fn list_events(q: ListEvents, names: Arc<Names>) -> Result<Fetch<Page<Event>>> {
    let read = move |data: &Json| Page::read(data, |item| Event::read(item, &names));
    Ok(Fetch::get("listEvents", "/events".to_owned(), read)
        .param("place", q.place)
        .param("stream", q.stream)
        .param("visit", q.visit)
        .param("kind", q.kind)
        .time("from", q.from_)?
        .time("to", q.to)?
        .param("order", q.order)
        .param("limit", q.limit)
        .param("cursor", q.cursor))
}

pub(crate) fn get_counts(q: GetCounts) -> Result<Fetch<Counts>> {
    Ok(Fetch::get("getCounts", "/counts".to_owned(), Counts::read)
        .param("place", q.place)
        .param("kind", q.kind)
        .param("zone", q.zone)
        .param("min_s", q.min_s)
        .time("from", q.from_)?
        .time("to", q.to)?
        .param("bucket", q.bucket))
}

pub(crate) fn live(q: Live) -> Result<Open> {
    let call = Open::new("live", "/live".to_owned(), EVENTS, ())
        .param("place", q.place)
        .param("stream", q.stream)
        .param("kinds", q.kinds)
        .time("since", q.since)?
        .param("max_s", q.max_s);
    Ok(Call { last_event_id: q.last_event_id, ..call })
}

pub(crate) fn export_log(q: ExportLog) -> Result<Open> {
    Ok(Open::new("exportLog", "/export".to_owned(), "application/x-ndjson", ())
        .param("place", q.place)
        .time("from", q.from_)?
        .time("to", q.to)?
        .param("kinds", q.kinds))
}

// ---- reading replies ------------------------------------------------------------------------------------------------
fn picture(reply: &Reply, source: &str) -> Result<Picture> {
    if reply.content.is_empty() {
        let words = format!("picture of {source}: the reply is empty");
        return Err(OutdoorsError::decode(words).with_status(reply.status));
    }
    let time = reply.headers.get("X-OM3-Time").and_then(DateTime::parse);
    Ok(Picture { jpeg: reply.content.clone(), time, source: source.to_owned() })
}

/// The Prometheus text format: `name{label="value",...} number`; lines that are not that are left out.
pub(crate) fn read_metrics(text: &str) -> Metrics {
    Metrics { text: text.to_owned(), items: text.split('\n').filter_map(metric).collect() }
}

fn metric(line: &str) -> Option<Metric> {
    let (head, number) = line.trim_matches([' ', '\t', '\r']).rsplit_once([' ', '\t'])?;
    let head = head.trim_end_matches([' ', '\t']);
    let (name, labels) = match head.split_once('{') {
        None => (head, BTreeMap::new()),
        Some((name, inside)) => (name.strip_suffix(' ').unwrap_or(name), labels(inside.strip_suffix('}')?)?),
    };
    is_name(name, &[':']).then_some(Metric { name: name.to_owned(), labels, value: number.parse().ok()? })
}

/// Whether this is a name: ASCII letters, digits (but not the first one), `_`, and these.
fn is_name(text: &str, more: &[char]) -> bool {
    let fine = |c: char| c.is_ascii_alphanumeric() || c == '_' || more.contains(&c);
    text.chars().all(fine) && text.starts_with(|c: char| !c.is_ascii_digit())
}

/// `a="x",b="y"`; none when it is not that. A value may hold `\"`, `\\` and `\n`.
fn labels(text: &str) -> Option<BTreeMap<String, String>> {
    let mut out = BTreeMap::new();
    let mut text = text;
    while !text.is_empty() {
        let (name, rest) = text.trim_start_matches([' ', ',']).split_once("=\"")?;
        let mut value = String::new();
        let mut chars = rest.char_indices();
        let end = loop {
            match chars.next()? {
                (at, '"') => break at,
                (_, '\\') => match chars.next()?.1 {
                    'n' => value.push('\n'),
                    same @ ('"' | '\\') => value.push(same),
                    other => value.extend(['\\', other]),
                },
                (_, other) => value.push(other),
            }
        };
        if !is_name(name, &[]) {
            return None;
        }
        out.insert(name.to_owned(), value);
        text = rest[end + 1..].trim_start_matches([' ', ',']);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use serde_json::Map;

    use super::*;
    use crate::fixtures::{by_value, load, read as file};
    use crate::live::{read_frame, read_plain_event};
    use crate::sse::SseParser;

    fn said(text: String) -> Value {
        json!({"describe": text})
    }

    fn all<T>(items: &[T], plain: impl Fn(&T) -> Value) -> Value {
        json!({"items": items.iter().map(plain).collect::<Vec<_>>()})
    }

    fn paged<T>(page: &Page<T>, plain: impl Fn(&T) -> Value) -> Value {
        let iso = |t: Option<DateTime>| t.map(|t| t.to_string());
        let mut out = all(&page.items, plain);
        out["next"] = json!(page.next);
        (out["from"], out["to"]) = (json!(iso(page.start)), json!(iso(page.end)));
        out
    }

    fn frame(frame: &Frame) -> Value {
        let objects: Vec<_> = frame.objects.iter().map(|o| &o.id).collect();
        let (time, packet) = (frame.time.to_string(), frame.packet().is_some());
        json!({"frame": frame.g, "run": frame.run, "time": time, "objects": objects, "packet": packet})
    }

    fn pictured(picture: &Picture) -> Value {
        json!({"describe": picture.describe(), "to_dict": picture.to_value()})
    }

    /// What is read in a reply, as plain data.
    fn read(operation: &str, path: &str, reply: &Reply) -> Result<Value> {
        if reply.status >= 400 {
            return Err(OutdoorsError::from_reply(reply.status, &reply.content, reply.headers.get("Retry-After")));
        }
        let parts: Vec<&str> = path.trim_start_matches(BASE).split('/').collect();
        let (id, names) = (parts.get(2).copied().unwrap_or_default(), Names::none());
        let text = String::from_utf8_lossy(&reply.content);
        Ok(match operation {
            "getRoot" => said(get_root().read(reply)?.describe()),
            "getOpenApi" => json!({"operations": get_open_api().read(reply)?["paths"].as_object().map_or(0, Map::len)}),
            "getHealth" => {
                let health = get_health().read(reply)?;
                json!({"status": health.status, "boot": health.boot, "uptime_s": health.uptime_s})
            }
            "getMetrics" => {
                let items = get_metrics().read(reply)?.items;
                let plain = |m: &Metric| json!([m.name, m.labels, Some(m.value).filter(|value| value.is_finite())]);
                json!({"metrics": items.iter().map(plain).collect::<Vec<_>>()})
            }
            "listStreams" => all(&list_streams(ListStreams::default()).read(reply)?, |s| said(s.describe())),
            "getStream" => said(get_stream(id).read(reply)?.describe()),
            "listStreamFrames" => paged(&list_stream_frames(id, ListStreamFrames::default())?.read(reply)?, frame),
            "getFrame" => frame(&get_frame(id, GetFrame::default()).read(reply)?),
            "getStreamPicture" => pictured(&get_stream_picture(id, None)?.read(reply)?),
            "listPlaces" => all(&list_places().read(reply)?, |p| said(p.describe())),
            "getPlace" => said(get_place(id).read(reply)?.describe()),
            "getNow" => said(get_now(id, GetNow::default(), names)?.read(reply)?.describe()),
            "getAlignment" => said(get_alignment(id).read(reply)?.describe()),
            "listVisits" => paged(&list_visits(ListVisits::default())?.read(reply)?, |v| said(v.describe())),
            "getVisit" => said(get_visit(id).read(reply)?.describe()),
            "getVisitPath" => {
                let path = get_visit_path(id, None).read(reply)?;
                let points = path.points.iter().map(|p| json!([p.time.to_string(), p.x, p.y, p.cameras, p.mode]));
                json!({"visit": path.visit, "units": path.units, "points": points.collect::<Vec<_>>()})
            }
            "getVisitPicture" => pictured(&get_visit_picture(id, None).read(reply)?),
            "listEvents" => paged(&list_events(ListEvents::default(), names)?.read(reply)?, |e| said(e.describe())),
            "getCounts" => said(get_counts(GetCounts::default())?.read(reply)?.describe()),
            "exportLog" => json!({"lines": text.lines().collect::<Vec<_>>()}),
            _ => {
                let mut parser = SseParser::new();
                let events = parser.feed(&reply.content)?;
                let message = |event| read_plain_event(event).map(|m| json!({"id": m.id(), "describe": m.describe()}));
                let one = |event| if operation == "live" { json!(message(event)) } else { framed(event) };
                let events: Vec<Value> = events.iter().map(one).collect();
                json!({"events": events, "comments": parser.comments})
            }
        })
    }

    fn framed(event: &crate::sse::SseEvent) -> Value {
        read_frame(event).as_ref().map_or_else(|| json!(event.event), frame)
    }

    #[test]
    fn replies() {
        let (index, wanted) = (load("api/INDEX.json"), load("golden/api.json"));
        let replies = index["replies"].as_array().unwrap();
        for case in replies {
            let text = |key: &str| case[key].as_str().unwrap();
            let headers = case["reply_headers"].as_object().unwrap().iter();
            let headers = headers.map(|(name, value)| (name.as_str(), value.as_str().unwrap())).collect();
            let content = file(&format!("api/{}", text("file"))).into();
            let reply = Reply { status: case["status"].as_u64().unwrap() as u16, headers, content };
            let got = read(text("operation"), text("path"), &reply).unwrap_or_else(|e| {
                let error = json!({
                    "code": e.code.as_str(), "status": e.status, "field": e.field, "retry_ms": e.retry_ms,
                    "retryable": e.is_retryable(),
                });
                json!({"error": error})
            });
            assert_eq!(by_value(&got), by_value(&wanted[text("name")]), "{}", text("name"));
        }
        assert_eq!((replies.len(), wanted.as_object().unwrap().len()), (68, 68));
    }

    #[test]
    fn metrics() {
        let read = |line: &str| -> Vec<Value> {
            let items = read_metrics(line).items;
            items.iter().map(|m| json!([m.name, m.labels, m.value.to_string()])).collect()
        };
        for (line, name, labels, value) in [
            (r#"x{path="C:\\new"} 1"#, "x", json!({"path": r"C:\new"}), "1"),
            (r#"x{path="a\nb\"c\t"} 1"#, "x", json!({"path": "a\nb\"c\\t"}), "1"),
            (r#"x{a="} 1"} 2"#, "x", json!({"a": "} 1"}), "2"),
            ("x{a=\"\u{2028}\", b=\"2\",}\t1.5e3\r", "x", json!({"a": "\u{2028}", "b": "2"}), "1500"),
            ("x{} .5", "x", json!({}), "0.5"),
            (":a_1 {} +5.", ":a_1", json!({}), "5"),
            ("x -Inf", "x", json!({}), "-inf"),
            ("x NaN", "x", json!({}), "NaN"),
        ] {
            assert_eq!(read(line), [json!([name, labels, value])], "{line}");
        }
        for line in [
            "",
            "x",
            "x 1 1700000000",
            "not a metric 5",
            "x 1_0",
            "x 0x10",
            "x \u{661}",
            r#"x{a="1"}1"#,
            r#"x{1a="1"} 1"#,
            r#"x{a="1} 1"#,
            r#"x{a="1\"} 1"#,
            r#"x{a="1\} 1"#,
            r#"x{a=1} 1"#,
            r#"x{a="1" 1"#,
            "x{ } 1",
            "x  {} 1",
            "{} 1",
            "# HELP x y",
            "1x 1",
            "x.y 1",
        ] {
            assert_eq!(read(line), Vec::<Value>::new(), "{line}");
        }
        assert_eq!(read("a 1\n\nb 2\n").len(), 2);
    }

    #[test]
    fn addresses() {
        let call = list_stream_frames("cam a/\u{436}", ListStreamFrames::default()).unwrap();
        let call = call
            .param("layers", Some(Kinds::from(["clean", "raw"])))
            .param("every", Some(2.0))
            .param("every", Some(0.4));
        assert_eq!(call.target(), "/api/v3/streams/cam%20a%2F%D0%B6/frames?layers=clean%2Craw&every=0.4");
        let call =
            list_visits(ListVisits { complete: Some(true), min_s: Some(60.0), ..ListVisits::default() }).unwrap();
        assert_eq!(
            call.clone().param("limit", Some(5_usize)).target(),
            "/api/v3/visits?complete=true&min_s=60&limit=5"
        );
        assert_eq!(call.target(), "/api/v3/visits?complete=true&min_s=60");
    }
}
