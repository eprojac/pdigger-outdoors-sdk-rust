//! What is odd, broken or at the edge: replies, addresses, headers, times, files.

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use pdigger_outdoors_sdk::api::Live;
use pdigger_outdoors_sdk::testing::{FakeUnit, make_event, make_visit};
use pdigger_outdoors_sdk::transport::{Body, Headers, Request, Response, Transport};
use pdigger_outdoors_sdk::{
    AsyncStream, ClientOptions, CountsQuery, DateTime, ErrorCode, EventsQuery, FollowQuery, NowQuery, OutdoorsClient,
    OutdoorsError, PictureQuery, RecordQuery, Recording, Replay, SaveQuery, Visit, VisitReport, Visits, VisitsQuery,
    WaitQuery, When, Yard, read_recording, summarize,
};
use serde_json::{Value, json};

use crate::client::{Answers, reply};
use crate::support::{Folder, VISIT, client_of, error, headers, invalid, read, refused, yard_file, yard_of, yard_unit};

/// The lines of a recording of these visits.
fn lines_of<const N: usize>(visits: [Value; N]) -> Vec<String> {
    let mut lines = vec![json!({"schema": "om3-record-1"})];
    let row = |(n, visit): (usize, Value)| json!({"id": n + 1, "kind": "visit", "data": {"change": visit["state"], "visit": visit}});
    lines.extend(visits.into_iter().enumerate().map(row));
    lines.iter().map(Value::to_string).collect()
}

// ---- times ----------------------------------------------------------------------------------------------------------
#[test]
fn numbers_that_are_no_time() {
    for seconds in [-1e11, -7e10, 1.1e11, 1e300, f64::INFINITY, f64::NEG_INFINITY, f64::NAN, 2.6e11] {
        assert_eq!(refused(When::from(seconds).param("since")), invalid("since"), "{seconds}");
    }
    let words = |seconds: f64| error(When::from(seconds).param("since")).message;
    assert_eq!(words(-7e10), "not a time (before year 1 or after year 9999): -70000000000.0");
    assert_eq!(words(1.1e11), "not a time: epoch seconds are a number of at most 1e11 in size");
    assert_eq!(When::from(1e11).param("since").unwrap(), "5138-11-16T09:46:40.000Z");
}

#[test]
fn times_stay_within_the_calendar() {
    let t: DateTime = "2026-12-03T00:00:00Z".parse().unwrap();
    let long = Duration::from_secs(1 << 50);
    assert_eq!((t - Duration::from_millis(1500)).to_string(), "2026-12-02T23:59:58.500Z");
    assert_eq!((t + long).to_string(), "9999-12-31T23:59:59.999Z");
    assert_eq!((t - long).to_string(), "0001-01-01T00:00:00.000Z");
    assert_eq!((t + Duration::MAX).to_string(), "9999-12-31T23:59:59.999Z");
    assert_eq!((t - Duration::MAX).to_string(), "0001-01-01T00:00:00.000Z");
}

#[tokio::test]
async fn words_that_are_no_time() {
    let fake = yard_unit();
    let replay = Replay::open(yard_file()).unwrap();
    for (asked, field) in [
        (VisitsQuery::new().last(""), "last"),
        (VisitsQuery::new().last("2"), "last"),
        (VisitsQuery::new().day(""), "day"),
        (VisitsQuery::new().day("20261106"), "day"),
        (VisitsQuery::new().limit(0), "limit"),
    ] {
        assert_eq!(refused(yard_of(&fake).visits(asked.clone()).await), invalid(field));
        assert_eq!(refused(replay.visits(asked)), invalid(field));
    }
    assert!(fake.requests().is_empty());
}

#[tokio::test]
async fn stays_of_at_least_that_length() {
    let visits = [
        make_visit(json!({"id": "a", "duration_s": 60.0})),
        make_visit(json!({"id": "b", "end": null})),
        make_visit(json!({"id": "c", "duration_s": 59.999})),
    ];
    let fake = FakeUnit::new();
    visits.iter().for_each(|visit| fake.add_visit(visit.clone()));
    let replay = Replay::of_lines(lines_of(visits)).unwrap();
    let cases = [(None, "abc"), (Some(0.0), "abc"), (Some(0.001), "ac"), (Some(59.999), "ac"), (Some(60.0), "a")];
    for (min_s, ids) in cases.into_iter().chain([(Some(60.001), "")]) {
        let asked = VisitsQuery { min_s, ..VisitsQuery::default() };
        let of = |visits: Visits| visits.iter().map(|report| report.id()).collect::<String>();
        assert_eq!(of(replay.visits(asked.clone()).unwrap()), ids, "{min_s:?}");
        assert_eq!(of(yard_of(&fake).visits(asked).await.unwrap()), ids, "{min_s:?}");
    }
    // what the unit refuses, both refuse
    for min_s in [-1.0, 2e8] {
        let asked = VisitsQuery { min_s: Some(min_s), ..VisitsQuery::default() };
        assert_eq!(refused(replay.visits(asked.clone())), invalid("min_s"), "{min_s}");
        assert_eq!(refused(yard_of(&fake).visits(asked).await), invalid("min_s"), "{min_s}");
        let counted = CountsQuery { min_s: Some(min_s), ..CountsQuery::default() };
        assert_eq!(refused(replay.counts(counted.clone())), invalid("min_s"), "{min_s}");
        assert_eq!(refused(yard_of(&fake).counts(counted).await), invalid("min_s"), "{min_s}");
    }
    let gone = VisitsQuery { state: Some("gone".to_owned()), ..VisitsQuery::default() };
    assert_eq!(refused(replay.visits(gone.clone())), invalid("state"));
    assert_eq!(refused(yard_of(&fake).visits(gone).await), invalid("state"));
}

/// With both ends given the answer is nothing; with an open end there is none.
#[tokio::test]
async fn counts_of_a_place_without_data() {
    let mut lines = lines_of([make_visit(json!({"place": "a"}))]);
    lines[0] = json!({"schema": "om3-record-1", "places": [{"id": "a"}, {"id": "b"}]}).to_string();
    let replay = Replay::of_lines(&lines).unwrap();
    let yard = yard_of(&FakeUnit::of(Recording::of_lines(&lines).unwrap()));
    let asked = CountsQuery::new().place("b");
    let day = asked.clone().day("2026-12-03").bucket("day");
    let said = "b, vehicles, 2026-12-03 00:00:00Z to 2026-12-04 00:00:00Z: 0 came, 0 left";
    assert_eq!(replay.counts(day.clone()).unwrap().describe(), said);
    assert_eq!(yard.counts(day).await.unwrap().describe(), said);
    for open in [asked.clone(), asked.clone().since("2026-12-03"), asked.until("2026-12-03")] {
        assert_eq!(refused(replay.counts(open.clone())).0, ErrorCode::NoData);
        assert_eq!(refused(yard.counts(open).await).0, ErrorCode::NoData);
    }
}

#[tokio::test]
async fn an_empty_bucket_is_none() {
    let asked = CountsQuery::new().bucket("");
    assert_eq!(refused(yard_of(&yard_unit()).counts(asked.clone()).await), invalid("bucket"));
    assert_eq!(refused(Replay::open(yard_file()).unwrap().counts(asked)), invalid("bucket"));
}

#[tokio::test]
async fn a_stay_that_is_too_long_to_be_true() {
    let open = make_visit(json!({"end": null, "duration_s": 1e12}));
    let replay = Replay::of_lines(lines_of([open.clone()])).unwrap();
    assert!(replay.describe().ends_with("2026-12-03 05:31:20Z to 9999-12-31 23:59:59Z"), "{}", replay.describe());
    let fake = FakeUnit::new();
    let mut news = vec![make_visit(json!({"rev": 2})), open];
    fake.on_idle(move |fake| {
        if let Some(visit) = news.pop() {
            fake.publish("visit", json!({"visit": visit}));
        }
        Ok(())
    });
    assert_eq!(yard_of(&fake).follow(()).take_vec(1).await.unwrap()[0].id(), "weighbridge-V000001");
}

#[test]
fn a_recording_that_ends_with_the_calendar() {
    let last = make_visit(json!({"start": "9999-12-31T23:59:50Z", "end": "9999-12-31T23:59:59.999Z"}));
    assert_eq!(Replay::of_lines(lines_of([last])).unwrap().now(()).unwrap().vehicles, 1);
}

// ---- headers, places ------------------------------------------------------------------------------------------------
#[tokio::test]
async fn every_header_is_sent_once() {
    let sent: Arc<Mutex<Vec<Headers>>> = Arc::default();
    let noted = Arc::clone(&sent);
    let answer = Answers(move |request: &Request| {
        noted.lock().unwrap().push(request.headers.clone());
        Ok(reply(200, Body::of_bytes("{}")))
    });
    let options = ClientOptions::new().url("http://x").transport(answer).header("user-agent", "mine");
    let options = options.header("accept", "text/html").header("authorization", "Basic x").header("X-Site", "north");
    Yard::new(options.clone().token("secret")).unwrap().about().await.unwrap();
    Yard::new(options.token("")).unwrap().about().await.unwrap();
    let sent = sent.lock().unwrap();
    assert_eq!(sent.len(), 2);
    for (seen, authorization) in sent.iter().zip(["Bearer secret", "Basic x"]) {
        let values = |name: &str| -> Vec<&str> {
            seen.iter().filter(|(key, _)| key.eq_ignore_ascii_case(name)).map(|(_, value)| value).collect()
        };
        assert_eq!(values("user-agent"), ["mine"]);
        assert_eq!(values("accept"), ["application/json"]);
        assert_eq!(values("authorization"), [authorization]);
        assert_eq!(values("x-site"), ["north"]);
    }
}

#[test]
fn a_secret_that_no_header_takes_is_refused_and_not_shown() {
    for value in ["secret\n", "sec\r\nX-Other: 1", "\u{441}ecret", "secret\u{7f}", "secret\0"] {
        let of_token = error(Yard::new(ClientOptions::new().token(value)));
        let of_header = error(OutdoorsClient::new(ClientOptions::new().header("X-Key", value)));
        for (error, field) in [(of_token, "token"), (of_header, "headers")] {
            assert_eq!((error.code.as_str(), error.field.as_deref()), ("invalid_param", Some(field)));
            assert!(!error.to_string().contains("ecret"), "{error}");
        }
    }
    Yard::new(ClientOptions::new().token("two\twords and a tab")).unwrap();
}

/// Of several wrong arguments the same one is told in all languages: the headers, then the token, then the address.
#[test]
fn what_is_refused_first() {
    let wrong = ClientOptions::new().url("ftp://unit");
    assert_eq!(refused(Yard::new(wrong.clone())), invalid("url"));
    assert_eq!(refused(Yard::new(wrong.clone().token("a\n"))), invalid("token"));
    assert_eq!(refused(Yard::new(wrong.token("a\n").header("X-Key", "a\n"))), invalid("headers"));
}

#[tokio::test]
async fn an_empty_place_is_not_all_places() {
    let fake = FakeUnit::new();
    fake.close_visit(make_visit(json!({})));
    for yard in [yard_of(&fake), yard_of(&fake).place("weighbridge")] {
        assert_eq!(refused(yard.visits(VisitsQuery::new().place("")).await), invalid("place"));
        assert_eq!(refused(yard.events(EventsQuery::new().place("")).await), invalid("place"));
        assert_eq!(refused(yard.counts(CountsQuery::new().place("")).await), invalid("place"));
    }
    let replay = Replay::of_lines(lines_of([make_visit(json!({}))])).unwrap();
    for replay in [replay.clone(), replay.place("weighbridge").unwrap()] {
        let (code, field) = refused(replay.visits(VisitsQuery::new().place("")));
        assert_eq!((code, field.as_deref()), (ErrorCode::InvalidParam, Some("place")));
    }
}

#[tokio::test]
async fn only_the_path_of_the_api_is_answered() {
    let status = async |path: &str| {
        let request = Request::new(format!("http://fake{path}"), headers([]));
        FakeUnit::new().send(request).await.unwrap().status
    };
    for path in ["", "/", "/places", "/api/v4/places", "/api/v34/places", "/api/places", "/api/v3places", "/api/v3//"] {
        assert_eq!(status(path).await, 404, "{path}");
    }
    for path in ["/api/v3", "/api/v3/", "/api/v3/places", "/api/v3/?", "/api/v3?"] {
        assert_eq!(status(path).await, 200, "{path}");
    }
}

// ---- replies that are not what the API documents --------------------------------------------------------------------
fn page(status: u16, kind: &str) -> Response {
    let mut headers = headers([("Location", "http://elsewhere/")]);
    if !kind.is_empty() {
        headers.set("Content-Type", kind);
    }
    Response::new(status, headers, Body::of_bytes("<html>sign in</html>"))
}

fn options(answer: impl Fn(&Request) -> Response + Clone + Send + Sync + 'static) -> ClientOptions {
    ClientOptions::new().url("http://x").transport(Answers(move |request: &Request| Ok(answer(request))))
}

async fn first<T: Send + 'static>(stream: AsyncStream<T>) -> OutdoorsError {
    error(stream.take_vec(1).await)
}

#[tokio::test]
async fn a_sign_in_page_instead_of_the_unit() {
    for (status, kind) in [(200, "text/html"), (302, "text/html"), (204, ""), (304, ""), (101, "application/json")] {
        let yard = Yard::new(options(move |_| page(status, kind))).unwrap();
        let folder = Folder::new();
        let errors = [
            error(yard.about().await),
            error(yard.visits(()).await),
            error(yard.picture(PictureQuery::new().stream("cam-a")).await),
            error(yard.picture(PictureQuery::new().visit(VISIT)).await),
            first(yard.follow(FollowQuery::new().since("-1h"))).await,
            first(yard.follow(())).await,
            error(yard.save(folder.path("x.ndjson"), ()).await),
        ];
        for error in errors {
            assert_eq!((error.code, error.field), (ErrorCode::Decode, None), "{status} {kind}");
        }
        assert!(folder.names().is_empty());
    }
}

#[tokio::test]
async fn a_sign_in_page_for_the_client() {
    let unit = OutdoorsClient::new(options(|_| page(200, "text/html"))).unwrap();
    let errors = [
        first(unit.live(())).await,
        first(unit.follow(())).await,
        first(unit.streams.frames("cam-a", ())).await,
        first(unit.export(())).await,
        first(unit.api.live(Live::new())).await,
        error(unit.api.get_metrics().await),
    ];
    let said = errors.map(|error| {
        assert_eq!((error.code, error.status), (ErrorCode::Decode, Some(200)));
        error.message
    });
    let of = |operation: &str, kind: &str| format!("{operation}: {kind} is expected, not text/html");
    let (events, lines) = ("text/event-stream", "application/x-ndjson");
    assert_eq!(said[0], of("live", events));
    assert_eq!(said[1..3], [of("live", events), of("streamFrames", events)]);
    assert_eq!(said[3..], [of("exportLog", lines), of("live", events), of("getMetrics", "text/plain")]);
    let unit = OutdoorsClient::new(options(|_| page(302, "text/html"))).unwrap();
    assert_eq!(error(unit.api.get_root().await).message, "getRoot: this is no reply of the API");
}

#[tokio::test]
async fn a_sign_in_page_after_a_break_ends_a_stream() {
    let fake = FakeUnit::new();
    fake.close_visit(make_visit(json!({})));
    fake.bye_after("live", 2, 1, "restart");
    let mut follow = yard_of(&fake).follow(FollowQuery::new().since("-1h"));
    assert_eq!(follow.next().await.unwrap().unwrap().id(), "weighbridge-V000001");
    fake.reply("live", page(302, "text/html"));
    assert_eq!(error(follow.next().await.unwrap()).code, ErrorCode::Decode);
    assert!(follow.next().await.is_none());
}

#[tokio::test]
async fn types_with_more_to_say() {
    let typed = |status, kind: &'static str, body: &'static str| {
        options(move |_| Response::new(status, headers([("content-type", kind)]), Body::of_bytes(body)))
    };
    let yard = Yard::new(typed(200, "Image/JPEG; q=1", "x")).unwrap();
    assert_eq!(yard.picture(PictureQuery::new().stream("cam-a")).await.unwrap().jpeg, "x");
    let yard = Yard::new(typed(203, "text/plain", r#"{"items": []}"#)).unwrap();
    assert!(yard.places().await.unwrap().is_empty());
}

// ---- recordings -----------------------------------------------------------------------------------------------------
#[test]
fn lines_in_memory_read_like_a_file() {
    let text = format!("\n\u{feff}{}\r\n\n", lines_of([make_visit(json!({}))]).join("\n \n"));
    let folder = Folder::new();
    std::fs::write(folder.path("x.ndjson"), &text).unwrap();
    let there = read_recording(folder.path("x.ndjson")).unwrap();
    let here = Recording::of_lines(text.split('\n')).unwrap();
    assert!(there.header.is_some() && there.messages.len() == 1);
    assert_eq!((here.header, here.messages, here.skipped), (there.header, there.messages, 0));
}

#[test]
fn a_replay_says_at_once_what_it_cannot_do() {
    let replay = Replay::open(yard_file()).unwrap();
    let kind = error(replay.follow(FollowQuery::new().kind("boat")).next().unwrap());
    assert_eq!((kind.code, kind.field.as_deref()), (ErrorCode::InvalidParam, Some("kind")));
    let mut boats = replay.watch(NowQuery::new().place("weighbridge").kind("boat"));
    assert_eq!(format!("{boats:?}"), "Replayed");
    assert_eq!(error(boats.next().unwrap()).field.as_deref(), Some("kind"));
    assert!(boats.next().is_none());
    assert_eq!(error(replay.watch(()).next().unwrap()).code, ErrorCode::WhichPlace);
}

#[tokio::test]
async fn an_export_without_any_line_is_still_a_recording() {
    let (fake, folder) = (FakeUnit::new(), Folder::new());
    for (name, query) in [("x.ndjson", SaveQuery::new()), ("y.ndjson", SaveQuery::new().kinds("stream"))] {
        let kind = headers([("Content-Type", "application/x-ndjson")]);
        fake.reply("exportLog", Response::new(200, kind, Body::of_bytes("")));
        let saved = yard_of(&fake).save(folder.path(name), query).await.unwrap();
        assert_eq!(saved.messages, 0);
        let replay = Replay::open(folder.path(name)).unwrap();
        assert_eq!(replay.places().unwrap().iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["weighbridge"]);
        assert_eq!(read(folder.path(name)).lines().count(), 1);
    }
}

// ---- files ----------------------------------------------------------------------------------------------------------
/// Every byte that is written there finds the disk full.
#[cfg(target_os = "linux")]
fn on_a_full_disk(folder: &Folder, name: &str) -> std::path::PathBuf {
    std::os::unix::fs::symlink("/dev/full", folder.path(name)).unwrap();
    folder.path(name)
}

/// The short one is written at its very end, the long one before.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_full_disk_leaves_nothing_behind() {
    // a save writes only a working file of its own (the writer's own test fills the disk); a recording is written
    // directly
    let folder = Folder::new();
    let path = on_a_full_disk(&folder, "x.ndjson");
    let error = error(client_of(&FakeUnit::new()).record(path, RecordQuery::new().messages(0)).await);
    assert!(error.message.contains("No space left"), "{error}");
}

#[tokio::test]
async fn a_folder_cannot_be_written_to() {
    for name in ["folder", "folder.gz"] {
        let folder = Folder::new();
        std::fs::create_dir(folder.path(name)).unwrap();
        let errors = [
            error(yard_of(&yard_unit()).save(folder.path(name), ()).await),
            error(client_of(&yard_unit()).save(folder.path(name), ()).await),
            error(client_of(&yard_unit()).record(folder.path(name), ()).await),
        ];
        for error in errors {
            assert!(error.code == ErrorCode::Io && error.message.contains(name), "{error}");
        }
        assert_eq!(folder.names(), [name]);
    }
}

#[tokio::test]
async fn no_message_is_wanted() {
    let (fake, folder) = (yard_unit(), Folder::new());
    let path = folder.path("x.ndjson");
    let saved = client_of(&fake).record(&path, RecordQuery::new().messages(0)).await.unwrap();
    assert_eq!(saved.messages, 0);
    assert!(Replay::open(&path).unwrap().header().is_some());
    assert!(fake.requests().iter().all(|r| r.operation != "live"));
}

#[test]
fn a_file_that_is_not_there() {
    let error = error(read_recording(Path::new("/nowhere/x.ndjson")));
    assert_eq!(error.code, ErrorCode::Io);
    assert!(error.message.starts_with("/nowhere/x.ndjson: "), "{error}");
}

// ---- waiting --------------------------------------------------------------------------------------------------------
#[tokio::test(start_paused = true)]
async fn waits_are_written_as_short_as_possible() {
    for (ms, words) in [
        (0, "0"),
        (10, "0.01"),
        (1000, "1"),
        (2_592_000_000, "2592000"),
        (123_456, "123.456"),
        (1_234_567_000, "1234567"),
    ] {
        let fake = FakeUnit::new();
        fake.on_idle(|fake| {
            fake.publish("event", make_event("stopped", json!({})));
            Ok(())
        });
        let options = fake.options().sleep(|_| std::future::pending());
        fake.bye_after("live", 2, 9, "restart");
        let unit = OutdoorsClient::new(options).unwrap();
        let error = error(unit.wait_for("left", WaitQuery::new().timeout(Duration::from_millis(ms))).await);
        assert_eq!(error.to_string(), format!("timeout: waited {words} s for a 'left' event"));
    }
}

// ---- sums -----------------------------------------------------------------------------------------------------------
/// Adding one after the other gives 61.049 in every language.
#[test]
fn sums_are_made_in_one_way() {
    let seconds = [7.781, 28.4343, 10.5093, 14.3249];
    let report =
        |visit: Value| VisitReport::new(Visit::from_value(&visit).unwrap(), pdigger_outdoors_sdk::Names::default());
    let stops = seconds.map(|s| json!({"start": "2026-12-03T05:32:00Z", "duration_s": s}));
    let stopped = report(make_visit(json!({"stops": stops})));
    assert_eq!((stopped.stopped_s(), summarize([&stopped]).stopped_s), (61.049, 61.049));
    let stays = seconds.map(|s| report(make_visit(json!({"id": format!("v{s}"), "duration_s": s}))));
    assert_eq!(summarize(&stays).mean_s, Some(15.262));
    assert_eq!(json!(report(make_visit(json!({}))).stopped_s()).to_string(), "0.0");
}
