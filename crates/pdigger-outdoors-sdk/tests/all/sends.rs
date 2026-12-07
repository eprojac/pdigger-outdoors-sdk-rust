//! Every operation and every call sends all that it is given. The queries are written out in full: a query with one more
//! field does not compile here until it is checked too.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use pdigger_outdoors_sdk::api::{
    ExportLog, GetCounts, GetFrame, GetNow, GetStreamPicture, GetVisitPath, GetVisitPicture, ListEvents,
    ListStreamFrames, ListStreams, ListVisits, Live, StreamFrames,
};
use pdigger_outdoors_sdk::testing::{FakeUnit, make_visit};
use pdigger_outdoors_sdk::transport::{Body, Request};
use pdigger_outdoors_sdk::{
    ClientOptions, ErrorCode, EventPages, ExportQuery, FollowQuery, FrameHistory, FramesQuery, Kinds, LiveQuery,
    OutdoorsClient, PacketsQuery, RecordQuery, Result, VisitPages, WaitQuery, WatchQuery, When,
};
use serde_json::json;

use crate::client::{Answers, reply};
use crate::support::{Folder, client_of, error, read, root};

/// What a request asks for: the path, the parameters in the order of their names, and where a log goes on.
#[derive(Debug, Clone, PartialEq)]
struct Asked {
    path: String,
    query: Vec<String>,
    last_event_id: Option<String>,
}

impl Asked {
    fn of(request: &Request) -> Self {
        let (path, query) = request.url.split_once('?').unwrap_or((&request.url, ""));
        Self::new(path, query, request.headers.get("Last-Event-ID"))
    }

    fn new(path: &str, query: &str, last_event_id: Option<&str>) -> Self {
        let mut query: Vec<String> = query.split('&').filter(|pair| !pair.is_empty()).map(str::to_owned).collect();
        query.sort();
        Self { path: path.to_owned(), query, last_event_id: last_event_id.map(str::to_owned) }
    }
}

type Sent = Arc<Mutex<Vec<Asked>>>;

/// A client of a unit that refuses everything; with `greets`, all but what comes before a call's own request: the places and
/// the streams (there are none), and the greeting of those who ask for visits.
fn refused_client(url: &str, greets: bool) -> (OutdoorsClient, Sent) {
    let sent = Sent::default();
    let noted = Arc::clone(&sent);
    let answers = Answers(move |request: &Request| {
        let asked = Asked::of(request);
        noted.lock().unwrap().push(asked.clone());
        let of_visits = asked.query.contains(&"kinds=visit".to_owned());
        let hello = "event: hello\ndata: {\"id\": 1, \"time\": \"2026-12-03T05:00:00Z\"}\n\n";
        let (status, body) = match asked.path.rsplit_once("/api/v3").unwrap().1 {
            "/places" | "/streams" if greets && asked.query.is_empty() => (200, r#"{"items": []}"#),
            "/live" if greets && of_visits => (200, hello),
            _ => (404, r#"{"error": {"code": "x"}}"#),
        };
        Ok(reply(status, Body::of_bytes(body)))
    });
    (OutdoorsClient::new(ClientOptions::new().url(url).transport(answers)).unwrap(), sent)
}

fn text(text: &str) -> Option<String> {
    Some(text.to_owned())
}

fn when(text: &str) -> Option<When> {
    Some(text.into())
}

fn kinds<const N: usize>(kinds: [&str; N]) -> Option<Kinds> {
    Some(kinds.into())
}

/// The names of the public functions of a module of the SDK.
fn functions(module: &str) -> BTreeSet<String> {
    let source = read(root().join(format!("crates/pdigger-outdoors-sdk/src/{module}.rs")));
    let lines = source.lines().filter_map(|line| line.trim_start().strip_prefix("pub "));
    let names = lines.filter_map(|line| line.trim_start_matches("async ").strip_prefix("fn "));
    names.map(|line| line.split(['(', '<']).next().unwrap().to_owned()).collect()
}

const VISITS: &str = "place=p&stream=s&kind=vehicle&type=car&load=none&state=open&zone=z%201&complete=false&min_s=2.5&\
                      from=-1h&to=2026-12-03&order=desc";

#[tokio::test]
async fn an_operation_sends_all_it_is_given() {
    let (unit, sent) = refused_client("http://unit/prefix", false);
    let api = &unit.api;
    let mut operations = BTreeSet::new();
    let mut check_all = |name: &str, refused: Result<()>, path: &str, query: &str, last: Option<&str>| {
        assert_eq!(error(refused).to_string(), "HTTP 404 x: x", "{name}");
        let wanted = Asked::new(&format!("http://unit/prefix/api/v3{path}"), query, last);
        assert_eq!(std::mem::take(&mut *sent.lock().unwrap()), [wanted], "{name}");
        operations.insert(name.to_owned());
    };
    let mut check = |name: &str, refused, path: &str, query: &str| check_all(name, refused, path, query, None);

    check("get_root", api.get_root().await.map(drop), "/", "");
    check("get_open_api", api.get_open_api().await.map(drop), "/openapi.json", "");
    check("get_health", api.get_health().await.map(drop), "/health", "");
    check("get_metrics", api.get_metrics().await.map(drop), "/metrics", "");
    let ask = ListStreams { place: text("p"), kind: text("camera") };
    check("list_streams", api.list_streams(ask).await.map(drop), "/streams", "place=p&kind=camera");
    check("get_stream", api.get_stream("a/b c").await.map(drop), "/streams/a%2Fb%20c", "");
    let ask = ListStreamFrames {
        from_: when("-1h"),
        to: when("2026-12-03"),
        limit: Some(7),
        cursor: text("a+b="),
        layers: kinds(["clean", "raw"]),
        every: Some(0.4),
    };
    let query = "from=-1h&to=2026-12-03&limit=7&cursor=a%2Bb%3D&layers=clean%2Craw&every=0.4";
    let frames = api.list_stream_frames("a/b", ask).await.map(drop);
    check("list_stream_frames", frames, "/streams/a%2Fb/frames", query);
    let ask = GetFrame { g: Some(5), layers: kinds(["raw"]) };
    check("get_frame", api.get_frame("a/b", ask).await.map(drop), "/streams/a%2Fb/frames/5", "layers=raw");
    let ask = StreamFrames { layers: kinds(["raw"]), max_s: Some(60) };
    let frames = api.stream_frames("a/b", ask).take_vec(1).await.map(drop);
    check("stream_frames", frames, "/streams/a%2Fb/live", "layers=raw&max_s=60");
    let picture = api.get_stream_picture("a/b", GetStreamPicture { at: when("now") }).await.map(drop);
    check("get_stream_picture", picture, "/streams/a%2Fb/picture", "at=now");
    check("list_places", api.list_places().await.map(drop), "/places", "");
    check("get_place", api.get_place("a/b").await.map(drop), "/places/a%2Fb", "");
    let now = api.get_now("a/b", GetNow { at: when("-5m"), kind: text("person") }).await.map(drop);
    check("get_now", now, "/places/a%2Fb/now", "at=-5m&kind=person");
    check("get_alignment", api.get_alignment("a/b").await.map(drop), "/places/a%2Fb/alignment", "");
    let ask = ListVisits {
        place: text("p"),
        stream: text("s"),
        kind: text("vehicle"),
        type_: text("car"),
        load: text("none"),
        state: text("open"),
        zone: text("z 1"),
        complete: Some(false),
        min_s: Some(2.5),
        from_: when("-1h"),
        to: when("2026-12-03"),
        order: text("desc"),
        limit: Some(7),
        cursor: text("a+b="),
    };
    let query = format!("{VISITS}&limit=7&cursor=a%2Bb%3D");
    check("list_visits", api.list_visits(ask).await.map(drop), "/visits", &query);
    check("get_visit", api.get_visit("a/b").await.map(drop), "/visits/a%2Fb", "");
    let path = api.get_visit_path("a/b", GetVisitPath { step: Some(2.0) }).await.map(drop);
    check("get_visit_path", path, "/visits/a%2Fb/path", "step=2");
    let picture = api.get_visit_picture("a/b", GetVisitPicture { when: text("left") }).await.map(drop);
    check("get_visit_picture", picture, "/visits/a%2Fb/picture", "when=left");
    let ask = ListEvents {
        place: text("p"),
        stream: text("s"),
        visit: text("v"),
        kind: text("left"),
        from_: when("-1h"),
        to: when("2026-12-03"),
        order: text("desc"),
        limit: Some(7),
        cursor: text("a+b="),
    };
    let query = "place=p&stream=s&visit=v&kind=left&from=-1h&to=2026-12-03&order=desc&limit=7&cursor=a%2Bb%3D";
    check("list_events", api.list_events(ask).await.map(drop), "/events", query);
    let ask = GetCounts {
        place: text("p"),
        kind: text("vehicle"),
        zone: text("z 1"),
        min_s: Some(2.5),
        from_: when("-1h"),
        to: when("2026-12-03"),
        bucket: text("day"),
    };
    let query = "place=p&kind=vehicle&zone=z%201&min_s=2.5&from=-1h&to=2026-12-03&bucket=day";
    check("get_counts", api.get_counts(ask).await.map(drop), "/counts", query);
    let ask = ExportLog { place: text("p"), from_: when("-1h"), to: when("2026-12-03"), kinds: kinds(["event"]) };
    let lines = api.export_log(ask).take_vec(1).await.map(drop);
    check("export_log", lines, "/export", "place=p&from=-1h&to=2026-12-03&kinds=event");
    let ask = Live {
        place: text("p"),
        stream: text("s"),
        kinds: kinds(["visit", "now"]),
        since: when("-1h"),
        max_s: Some(60),
        last_event_id: Some(5),
    };
    let messages = api.live(ask).take_vec(1).await.map(drop);
    check_all("live", messages, "/live", "place=p&stream=s&kinds=visit%2Cnow&since=-1h&max_s=60", Some("5"));
    assert_eq!(operations, functions("api"));
}

#[tokio::test]
async fn a_call_passes_on_all_it_is_given() {
    let (unit, sent) = refused_client("http://unit", true);
    let mut calls = BTreeSet::new();
    let mut check = |name: &str, refused: Result<()>, path: &str, query: &str| {
        assert_eq!(error(refused).to_string(), "HTTP 404 x: x", "{name}");
        let last = std::mem::take(&mut *sent.lock().unwrap()).pop().unwrap();
        assert_eq!(last, Asked::new(&format!("http://unit/api/v3{path}"), query, None), "{name}");
        calls.insert(name.to_owned());
    };
    let (place, stream, since, until) = (text("p"), text("s"), when("-1h"), when("2026-12-03"));
    let (min_s, every) = (Some(2.5), Some(0.5));

    let ask = LiveQuery {
        place: place.clone(),
        stream: stream.clone(),
        kinds: kinds(["now", "visit"]),
        since: since.clone(),
        last_id: None,
        resume: None,
        max_reconnects: None,
    };
    let refused = unit.live(ask).take_vec(1).await.map(drop);
    check("live", refused, "/live", "place=p&stream=s&kinds=now%2Cvisit&since=-1h");
    let ask = FollowQuery {
        place: place.clone(),
        stream: stream.clone(),
        kind: text("person"),
        zone: text("z"),
        since: since.clone(),
        max_reconnects: None,
    };
    let refused = unit.follow(ask).take_vec(1).await.map(drop);
    let query = "place=p&stream=s&kind=person&state=closed&zone=z&from=-1h&order=asc&limit=200";
    check("follow", refused, "/visits", query);
    let refused = unit.watch("p", WatchQuery { kind: text("person"), stream: stream.clone() }).take_vec(1).await;
    check("watch", refused.map(drop), "/live", "place=p&kinds=now");
    let ask = WaitQuery {
        place: place.clone(),
        stream: stream.clone(),
        kinds: kinds(["event", "visit"]),
        since: since.clone(),
        timeout: None,
    };
    let refused = unit.wait_for("left", ask).await.map(drop);
    check("wait_for", refused, "/live", "place=p&stream=s&kinds=event%2Cvisit&since=-1h");
    let ask = VisitPages {
        place: place.clone(),
        stream: stream.clone(),
        kind: text("vehicle"),
        type_: text("car"),
        load: text("none"),
        state: text("open"),
        zone: text("z 1"),
        complete: Some(false),
        min_s,
        since: since.clone(),
        until: until.clone(),
        order: text("desc"),
        limit: None,
    };
    let refused = unit.visits(ask).take_vec(1).await.map(drop);
    check("visits", refused, "/visits", &format!("{VISITS}&limit=200"));
    let ask = EventPages {
        place: place.clone(),
        stream: stream.clone(),
        visit: text("v"),
        kind: text("left"),
        since: since.clone(),
        until: until.clone(),
        order: text("desc"),
        limit: Some(300),
    };
    let refused = unit.events(ask).take_vec(1).await.map(drop);
    let query = "place=p&stream=s&visit=v&kind=left&from=-1h&to=2026-12-03&order=desc&limit=200";
    check("events", refused, "/events", query);
    let refused = unit.path("v", GetVisitPath { step: every }).await.map(drop);
    check("path", refused, "/visits/v/path", "step=0.5");
    let ask = |kinds| ExportQuery { place: place.clone(), since: since.clone(), until: until.clone(), kinds };
    let refused = unit.export(ask(kinds(["event", "visit"]))).take_vec(1).await.map(drop);
    check("export", refused, "/export", "place=p&from=-1h&to=2026-12-03&kinds=event%2Cvisit");
    let folder = Folder::new();
    let refused = unit.save(folder.path("x.ndjson"), ask(kinds(["event"]))).await.map(drop);
    check("save", refused, "/export", "place=p&from=-1h&to=2026-12-03&kinds=event");
    assert!(folder.names().is_empty());

    let streams = &unit.streams;
    let refused = streams.list(ListStreams { place: place.clone(), kind: text("camera") }).await.map(drop);
    check("list", refused, "/streams", "place=p&kind=camera");
    let ask = FramesQuery { since: since.clone(), layers: kinds(["raw"]), every, resume: None, max_reconnects: None };
    let refused = streams.frames("s", ask).take_vec(1).await.map(drop);
    check("frames", refused, "/streams/s/frames", "from=-1h&layers=raw&every=0.5&limit=200");
    let ask = FrameHistory { since: since.clone(), until, layers: kinds(["raw"]), every, limit: Some(7) };
    let refused = streams.history("s", ask).take_vec(1).await.map(drop);
    check("history", refused, "/streams/s/frames", "from=-1h&to=2026-12-03&layers=raw&every=0.5&limit=7");
    let ask = PacketsQuery { since, resume: None, max_reconnects: None };
    let refused = streams.packets("s", ask).take_vec(1).await.map(drop);
    check("packets", refused, "/streams/s/frames", "from=-1h&layers=clean%2Craw&limit=200");
    let refused = streams.picture("s", GetStreamPicture { at: when("-5m") }).await.map(drop);
    check("picture", refused, "/streams/s/picture", "at=-5m");

    let others = ["new", "url", "close", "names", "fits", "record"].map(str::to_owned);
    let all: BTreeSet<String> = functions("client").union(&functions("streams")).cloned().collect();
    assert_eq!(calls, all.difference(&others.into()).cloned().collect());
}

#[tokio::test]
async fn a_recording_is_of_what_was_asked_for() {
    let (fake, folder) = (FakeUnit::new(), Folder::new());
    fake.close_visit(make_visit(json!({})));
    let ask = RecordQuery {
        seconds: Some(Duration::from_secs(60)),
        messages: Some(1),
        place: text("weighbridge"),
        stream: text("cam-a"),
        kinds: kinds(["visit", "now"]),
        since: when("-1h"),
    };
    let saved = client_of(&fake).record(folder.path("x.ndjson"), ask).await.unwrap();
    assert_eq!(saved.messages, 1);
    let sent = fake.requests().into_iter().find(|seen| seen.operation == "live").unwrap();
    assert_eq!(
        serde_json::to_value(&sent.params).unwrap(),
        json!({"place": "weighbridge", "stream": "cam-a", "kinds": "visit,now", "since": "-1h"})
    );
}

/// Before the stored visits, `follow` asks for the beginning of the live messages it will read.
#[tokio::test]
async fn following_asks_where_the_log_is() {
    let (unit, sent) = refused_client("http://unit", true);
    let ask = FollowQuery::new().place("p").stream("s").since("-1h");
    assert_eq!(error(unit.follow(ask).take_vec(1).await).code, ErrorCode::from("x"));
    let first = sent.lock().unwrap()[0].clone();
    assert_eq!(first, Asked::new("http://unit/api/v3/live", "place=p&stream=s&kinds=visit", None));
}
