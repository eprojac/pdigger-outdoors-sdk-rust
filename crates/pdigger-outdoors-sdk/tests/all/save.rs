//! Saving history and recording live messages to files that `Replay` reads.

use std::io::{Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::StreamExt;
use futures::future::BoxFuture;
use futures::stream;
use pdigger_outdoors_sdk::testing::{Failure, FakeUnit, make_event, make_visit};
use pdigger_outdoors_sdk::transport::{Body, Request, Response, Transport};
use pdigger_outdoors_sdk::{
    CountsQuery, DateTime, ErrorCode, ExportQuery, FollowQuery, NowQuery, RecordQuery, Replay, SaveQuery, VisitsQuery,
    WaitQuery, Yard,
};
use serde_json::{Value, json};

use crate::client::reply;
use crate::support::{
    Folder, VISIT, assert_same, client_of, error, invalid, refused, yard_builder, yard_of, yard_unit,
};

/// The lines of a recording.
fn lines(path: &Path) -> Vec<Value> {
    let mut data = std::fs::read(path).unwrap();
    if path.extension().unwrap() == "gz" {
        let packed = std::mem::take(&mut data);
        flate2::read::GzDecoder::new(packed.as_slice()).read_to_end(&mut data).unwrap();
    }
    String::from_utf8(data).unwrap().lines().map(|line| serde_json::from_str(line).unwrap()).collect()
}

/// The kinds of the messages of a recording.
fn kinds(path: &Path) -> Vec<String> {
    lines(path)[1..].iter().map(|line| line["kind"].as_str().unwrap().to_owned()).collect()
}

#[tokio::test]
async fn a_saved_unit_says_the_same() {
    let folder = Folder::new();
    let path = folder.path("all.ndjson");
    let yard = yard_of(&yard_unit());
    let saved = yard.save(&path, ()).await.unwrap();
    let name = path.to_str().unwrap();
    let said = format!("saved 67 messages to {name} (visit 39, event 21, alignment 5, stream 2)");
    assert_eq!(saved.describe(), said);
    assert_eq!(saved.to_value(), json!({"path": name, "messages": 67, "kinds": saved.kinds}));
    let replay = Replay::open(&path).unwrap();
    let all = || VisitsQuery::new().kind("all");
    assert_same(&replay.visits(all()).unwrap().to_value(), &yard.visits(all()).await.unwrap().to_value(), "visits");
    assert_same(&replay.events(()).unwrap().to_value(), &yard.events(()).await.unwrap().to_value(), "events");
    assert_same(&replay.places().unwrap().to_value(), &yard.places().await.unwrap().to_value(), "places");
    assert_eq!(replay.counts(()).unwrap().describe(), yard.counts(()).await.unwrap().describe());
    assert_eq!(folder.names(), ["all.ndjson"]);
}

#[tokio::test]
async fn a_part_of_it() {
    let folder = Folder::new();
    let path = folder.path("x.ndjson.gz");
    let yard = yard_of(&yard_unit());
    let hour = SaveQuery::new().since("2026-12-03T06:00:00Z").until("2026-12-03T07:00:00Z").kinds(["visit"]);
    yard.stream("cam-a").save(&path, hour).await.unwrap();
    let header = &lines(&path)[0];
    assert_eq!((&header["place"], &header["kinds"]), (&json!("weighbridge"), &json!(["visit"])));
    let ids = |key: &str, id: &str| header[key].as_array().unwrap().iter().map(|o| o[id].clone()).collect::<Vec<_>>();
    assert_eq!(ids("places", "id"), ["weighbridge"]);
    assert_eq!(ids("streams", "id"), ["cam-a", "cam-b", "cam-c"]);
    assert_eq!(ids("alignments", "place"), ["weighbridge"]);
    assert!(kinds(&path).iter().all(|kind| kind == "visit"));
    let replay = Replay::open(&path).unwrap();
    assert!(replay.visits(VisitsQuery::new().kind("all")).unwrap().iter().all(|v| v.place() == Some("weighbridge")));
    let events = SaveQuery::new().day("2026-10-27").kinds("event");
    assert_eq!(yard.save(folder.path("y.ndjson"), events).await.unwrap().messages, 0);
    let both = SaveQuery::new().day("2026-10-27").kinds(vec!["visit".to_owned(), "event".to_owned()]);
    let both = yard.save(folder.path("z.ndjson"), both).await.unwrap();
    assert_eq!(json!(both.kinds), json!({"visit": 8}));
    let wrong = SaveQuery::new().last("1h").day("2026-10-27");
    assert_eq!(refused(yard.save(folder.path("w.ndjson"), wrong).await), invalid("last"));
    assert_eq!(folder.names(), ["x.ndjson.gz", "y.ndjson", "z.ndjson"]);
}

#[tokio::test]
async fn what_is_not_in_the_log_is_added() {
    let (fake, folder) = (FakeUnit::new(), Folder::new());
    fake.add_visit(make_visit(json!({"id": "weighbridge-V000001", "type": "car"})));
    fake.add_visit(make_visit(json!({"id": "weighbridge-V000002", "end": null})));
    fake.close_visit(make_visit(json!({"id": "weighbridge-V000003"})));
    fake.publish("event", make_event("stopped", json!({"id": "e1"})));
    fake.fail("getAlignment", Failure::new().status(404).code("no_data"));
    let path = folder.path("x.ndjson");
    yard_of(&fake).save(&path, ()).await.unwrap();
    let rows = lines(&path);
    assert_eq!(rows[0]["alignments"], json!([]));
    let said: Vec<Value> = rows[1..].iter().map(|row| json!([row["id"], row["kind"], row["data"]["change"]])).collect();
    let wanted = [
        json!([1, "visit", "closed"]),
        json!([2, "event", null]),
        json!([null, "visit", "closed"]),
        json!([null, "visit", "opened"]),
    ];
    assert_eq!(said, wanted);
    assert_eq!(Replay::open(&path).unwrap().visits(()).unwrap().len(), 3);
}

#[tokio::test]
async fn what_went_on_after_that_time_is_saved_as_it_is_now() {
    let visit = |n: usize, rev: i64, more: Value| {
        let mut visit = json!({"id": format!("weighbridge-V{n:06}"), "rev": rev});
        visit.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        make_visit(visit)
    };
    let (fake, folder) = (FakeUnit::new(), Folder::new());
    for n in 1..=5 {
        fake.publish("visit", json!({"change": "opened", "visit": visit(n, 1, json!({"end": null}))}));
    }
    fake.close_visit(visit(4, 2, json!({})));
    fake.add_visit(visit(1, 3, json!({}))); // closed since
    let part = json!({"state": "merged", "merged_into": "weighbridge-V000001"});
    fake.add_visit(visit(2, 2, part)); // part of another since
    fake.add_visit(visit(3, 2, json!({"end": null, "type": "car"}))); // still here, and now known to be a car
    let (path, yard) = (folder.path("x.ndjson"), yard_of(&fake));
    yard.save(&path, ()).await.unwrap();
    let added = lines(&path).into_iter().skip(1).filter(|row| row["id"].is_null());
    let added: Vec<Value> = added.map(|row| json!([row["data"]["change"], row["data"]["visit"]["id"]])).collect();
    let wanted = [
        json!(["closed", "weighbridge-V000001"]),
        json!(["updated", "weighbridge-V000003"]),
        json!(["merged", "weighbridge-V000002"]),
    ];
    assert_eq!(added, wanted);
    let replay = Replay::open(&path).unwrap();
    let states: Vec<String> = replay.visits(()).unwrap().iter().map(|v| v.state().to_owned()).collect();
    assert_eq!(states, ["closed", "open", "closed", "open"]);
    for state in [None, Some("open"), Some("closed"), Some("merged")] {
        let ask = || VisitsQuery { state: state.map(str::to_owned), ..VisitsQuery::default() };
        let (of_file, of_unit) = (replay.visits(ask()).unwrap(), yard.visits(ask()).await.unwrap());
        assert_same(&of_file.to_value(), &of_unit.to_value(), "visits");
    }
    let mut closed: Vec<String> = replay.follow(()).map(|report| report.unwrap().id().to_owned()).collect();
    closed.sort();
    assert_eq!(closed, ["weighbridge-V000001", "weighbridge-V000004"]);
}

#[tokio::test]
async fn a_visit_that_turns_out_to_have_ended_before_that_time() {
    let (fake, folder) = (FakeUnit::new(), Folder::new());
    let open = make_visit(json!({"start": "2026-12-03T05:00:00Z", "end": null, "duration_s": 590}));
    let at = DateTime::parse("2026-12-03T05:10:02Z").unwrap();
    fake.publish_at(at, "visit", json!({"change": "updated", "visit": open}));
    fake.add_visit(make_visit(json!({"start": "2026-12-03T05:00:00Z", "end": "2026-12-03T05:09:50Z", "rev": 2})));
    let other = json!({"id": "weighbridge-V000002", "start": "2026-12-03T05:20:00Z", "end": "2026-12-03T05:30:00Z"});
    fake.close_visit(make_visit(other));
    let (yard, path, since) = (yard_of(&fake), folder.path("x.ndjson"), "2026-12-03T05:10:00Z");
    yard.save(&path, SaveQuery::new().since(since)).await.unwrap();
    let replay = Replay::open(&path).unwrap();
    let ask = || VisitsQuery::new().since(since);
    let of_unit = yard.visits(ask()).await.unwrap();
    assert_eq!(of_unit.iter().map(|v| v.id()).collect::<Vec<_>>(), ["weighbridge-V000002"]);
    assert_same(&replay.visits(ask()).unwrap().to_value(), &of_unit.to_value(), "visits");
    assert!(replay.visits(VisitsQuery::new().state("open")).unwrap().is_empty());
}

#[tokio::test]
async fn a_visit_that_is_gone_meanwhile() {
    // the log says that it was open, and the unit does not know it any more
    let (fake, folder) = (FakeUnit::new(), Folder::new());
    let open = make_visit(json!({"end": null}));
    let log = [json!({"schema": "om3-record-1"}), json!({"id": 1, "kind": "visit", "data": {"visit": open}})];
    for (path, refusal) in [("x.ndjson", None), ("y.ndjson", Some(500))] {
        fake.reply("exportLog", export(&log));
        if let Some(status) = refusal {
            fake.fail("getVisit", Failure::new().status(status).code("internal"));
        }
        let saved = yard_of(&fake).save(folder.path(path), ()).await;
        match refusal {
            None => assert_eq!(saved.unwrap().messages, 1),
            Some(_) => assert_eq!(error(saved).code, ErrorCode::Internal),
        }
    }
    assert_eq!(folder.names(), ["x.ndjson"]);
}

#[tokio::test]
async fn events_without_an_id() {
    let (fake, folder) = (FakeUnit::new(), Folder::new());
    for visit in [json!("weighbridge-V000001"), Value::Null] {
        let mut event = make_event("stopped", json!({"visit": visit}));
        event.as_object_mut().unwrap().remove("id");
        fake.publish("event", event);
    }
    fake.publish("stream", json!({"id": "cam-a", "place": "weighbridge"}));
    let path = folder.path("x.ndjson");
    yard_of(&fake).save(&path, ()).await.unwrap();
    assert_eq!(kinds(&path), ["event", "event", "stream"]);
}

/// An export of these lines.
fn export(rows: &[Value]) -> Response {
    let text: String =
        rows.iter().map(|row| row.as_str().map_or_else(|| row.to_string(), str::to_owned) + "\n").collect();
    reply(200, Body::of_bytes(text))
}

#[tokio::test]
async fn an_export_without_a_header() {
    let (fake, folder) = (FakeUnit::new(), Folder::new());
    let visit = make_visit(json!({}));
    fake.add_visit(visit.clone());
    fake.publish("event", make_event("stopped", json!({"id": "e1"})));
    let rows = [
        json!({"id": 1, "kind": "visit", "data": {"change": "closed", "visit": visit}}),
        json!({"id": 2, "kind": "odd", "data": 5}),
        json!({"id": 3, "kind": "visit", "data": {"visit": 5}}),
        json!({"id": 4}),
        json!({"id": 5, "kind": 6}),
    ];
    fake.reply("exportLog", export(&rows));
    let path = folder.path("x.ndjson");
    let saved = yard_of(&fake).save(&path, ()).await.unwrap();
    assert_eq!(lines(&path)[0]["schema"], "om3-record-1");
    assert_eq!(json!(saved.kinds), json!({"visit": 2, "odd": 1, "event": 1, "None": 2}));
}

#[tokio::test]
async fn an_export_that_is_none() {
    let (fake, folder) = (FakeUnit::new(), Folder::new());
    for (row, words) in [("no json", "a line is not JSON ("), ("[]", "a line is not a JSON object")] {
        fake.reply("exportLog", export(&[json!(row)]));
        let error = error(yard_of(&fake).save(folder.path("x.ndjson"), ()).await);
        assert_eq!(error.code, ErrorCode::Decode);
        assert!(error.message.starts_with(&format!("exportLog: {words}")), "{error}");
    }
    fake.fail("listPlaces", Failure::new().status(500).code("internal"));
    assert_eq!(error(yard_of(&fake).save(folder.path("x.ndjson"), ()).await).code, ErrorCode::Internal);
    assert_eq!(folder.names(), Vec::<String>::new());
    // a file that cannot be
    let nowhere = error(yard_of(&fake).save(folder.path("none/x.ndjson"), ()).await);
    assert_eq!(nowhere.code, ErrorCode::Io);
    std::fs::create_dir(folder.path("taken.ndjson")).unwrap();
    let taken = error(yard_of(&fake).save(folder.path("taken.ndjson"), ()).await);
    assert_eq!(taken.code, ErrorCode::Io);
    assert_eq!(folder.names(), ["taken.ndjson"]);
}

#[tokio::test]
async fn an_export_line_that_does_not_end() {
    let (fake, folder) = (FakeUnit::new(), Folder::new());
    let long = vec![b'x'; (64 << 20) + 1];
    for body in [long.clone(), [long, b"\n".to_vec()].concat()] {
        fake.reply("exportLog", reply(200, Body::of_bytes(body)));
        let error = error(yard_of(&fake).save(folder.path("x.ndjson"), ()).await);
        assert_eq!(error.to_string(), "decode: exportLog: a line is longer than 67108864 bytes");
    }
    assert_eq!(folder.names(), Vec::<String>::new());
}

#[tokio::test]
async fn a_full_disk() {
    let full = Path::new("/dev/full");
    if !full.exists() {
        return;
    }
    // what is written directly notices it at once, or at the end
    let fake = yard_builder().stored(5).build();
    let some = RecordQuery::new().messages(1).since("2026-10-27");
    assert_eq!(error(client_of(&fake).record(full, some).await).code, ErrorCode::Io);
}

/// A transport that may answer a request itself before the fake unit does.
#[derive(Clone)]
struct First<F>(FakeUnit, F);

impl<F: Fn(&Request) -> Option<Response> + Clone + Send + Sync + 'static> Transport for First<F> {
    fn send(&self, request: Request) -> BoxFuture<'static, pdigger_outdoors_sdk::Result<Response>> {
        match (self.1)(&request) {
            Some(response) => Box::pin(std::future::ready(Ok(response))),
            None => self.0.send(request),
        }
    }
}

/// The lists after the export ask for the export's own times: "-1h" and "now" sent again would mean later ones.
#[tokio::test]
async fn a_window_of_words_keeps_the_times_the_unit_worked_out() {
    let (fake, folder) = (FakeUnit::new(), Folder::new());
    fake.publish("event", make_event("stopped", json!({"id": "e0", "time": "2026-12-03T11:01:00.000Z"})));
    fake.forget(1); // only in the history now
    fake.publish("event", make_event("stopped", json!({"id": "e1", "time": "2026-12-03T12:00:00.000Z"})));
    let (unit, moved) = (fake.clone(), Arc::new(AtomicBool::new(false)));
    let clock_goes_on = move |request: &Request| {
        if request.url.contains("/visits") && !moved.swap(true, Ordering::SeqCst) {
            // the unit's clock goes on while it is saved
            unit.publish("event", make_event("stopped", json!({"id": "e2", "time": "2026-12-03T12:02:00.000Z"})));
        }
        None
    };
    let yard = Yard::new(fake.options().transport(First(fake.clone(), clock_goes_on))).unwrap();
    let path = folder.path("x.ndjson");
    yard.save(&path, SaveQuery::new().since("-1h").until("now")).await.unwrap();
    let lists = fake.requests().into_iter().filter(|r| r.operation == "listVisits" || r.operation == "listEvents");
    let asked: Vec<String> = lists.map(|r| format!("{} {}", r.params["from"], r.params["to"])).collect();
    assert_eq!(asked, ["2026-12-03T11:00:00.000Z 2026-12-03T12:00:00.000Z"; 3]);
    let events: Vec<Value> = lines(&path)[1..].iter().map(|line| line["data"]["id"].clone()).collect();
    assert_eq!(events, [json!("e1"), json!("e0")]);
}

/// A page is written before the next one is asked for; when a later page fails, nothing is left.
#[tokio::test]
async fn history_is_written_page_by_page() {
    let (fake, folder) = (FakeUnit::new(), Folder::new());
    for n in 0..201 {
        let time = format!("2026-12-03T05:{:02}:{:02}.000Z", n / 60, n % 60);
        fake.publish("event", make_event("stopped", json!({"id": format!("e{n:03}"), "time": time})));
    }
    fake.forget(201);
    let (part, written) = (folder.path("x.ndjson.part"), Arc::new(Mutex::new(0)));
    let seen = Arc::clone(&written);
    let second_page_fails = move |request: &Request| {
        (request.url.contains("/events?") && request.url.contains("cursor=")).then(|| {
            *seen.lock().unwrap() = std::fs::metadata(&part).unwrap().len();
            let refused = r#"{"error": {"code": "invalid_param", "message": "no", "field": "cursor"}}"#;
            reply(400, Body::of_bytes(refused))
        })
    };
    let yard = Yard::new(fake.options().transport(First(fake.clone(), second_page_fails))).unwrap();
    let error = error(yard.save(folder.path("x.ndjson"), SaveQuery::new().kinds("event")).await);
    assert_eq!(error.code, ErrorCode::InvalidParam);
    // 200 lines of some 200 bytes, all but what the writer keeps (8 KiB at most), were in the file
    assert!(*written.lock().unwrap() > 16_000, "{}", written.lock().unwrap());
    assert_eq!(folder.names(), Vec::<String>::new());
}

/// The second fails at once and leaves the first's working file alone.
#[tokio::test]
async fn two_saves_to_one_file_do_not_share_its_working_file() {
    let folder = Folder::new();
    std::fs::write(folder.path("y.ndjson.part"), "left by a save that was killed").unwrap();
    let error = error(yard_of(&yard_unit()).save(folder.path("y.ndjson"), ()).await);
    assert_eq!(error.code, ErrorCode::Io);
    assert_eq!(std::fs::read_to_string(folder.path("y.ndjson.part")).unwrap(), "left by a save that was killed");
    assert_eq!(folder.names(), ["y.ndjson.part"]);
}

/// A name that is no text is written as it is.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_name_that_is_no_text() {
    use std::os::unix::ffi::OsStrExt;
    let folder = Folder::new();
    let name = std::ffi::OsStr::from_bytes(b"x\xff.ndjson");
    yard_of(&yard_unit()).save(folder.path("").join(name), ()).await.unwrap();
    let names: Vec<_> = std::fs::read_dir(folder.path("")).unwrap().map(|entry| entry.unwrap().file_name()).collect();
    assert_eq!(names, [name]);
}

#[tokio::test]
async fn saving_with_the_client() {
    let (fake, folder) = (yard_unit(), Folder::new());
    let unit = client_of(&fake);
    let ask = ExportQuery::new().place("weighbridge").since("2026-12-03").until("now");
    let saved = unit.save(folder.path("x.ndjson"), ask).await.unwrap();
    assert!(saved.messages > 40);
    assert_eq!(Replay::open(&saved.path).unwrap().visits(()).unwrap().len(), 10);
    fake.fail("exportLog", Failure::new().status(500).code("internal"));
    let failed = unit.save(folder.path("y.ndjson"), ExportQuery::new().kinds("visit")).await;
    assert_eq!(error(failed).code, ErrorCode::Internal);
    let wrong = ExportQuery::new().since(f64::NAN);
    assert_eq!(refused(unit.save(folder.path("y.ndjson"), wrong).await), invalid("since"));
    assert_eq!(folder.names(), ["x.ndjson"]);
}

#[tokio::test]
async fn recording_the_live_messages() {
    let (fake, folder) = (yard_builder().stored(5).build(), Folder::new());
    let unit = client_of(&fake);
    let path = folder.path("x.ndjson.gz");
    let saved = unit.record(&path, RecordQuery::new().messages(40).since("2026-10-27")).await.unwrap();
    assert_eq!(saved.messages, 40);
    let rows = lines(&path);
    assert_eq!(rows[0]["kinds"], json!(["visit", "event", "alignment", "stream", "now"]));
    let made = rows[0]["recorded_from"].as_str().unwrap();
    assert!(made.starts_with("recorded from the live stream by pdigger-outdoors-sdk-rust/"), "{made}");
    let mut there = kinds(&path);
    there.sort();
    there.dedup();
    assert_eq!(there, ["alignment", "event", "now", "stream", "visit"]);
    assert!(rows[1..].iter().all(|row| row["time"].is_string()));
    let replay = Replay::open(&path).unwrap();
    assert!(replay.visits(()).unwrap().iter().any(|v| v.id() == VISIT));
    assert!(replay.counts(CountsQuery::new().bucket("day")).unwrap().total.arrived > 0);
    let one = RecordQuery::new().messages(1).place("weighbridge").stream("cam-a").kinds(["now"]);
    let saved = unit.record(folder.path("y.ndjson"), one).await.unwrap();
    assert_eq!(json!(saved.kinds), json!({"now": 1}));
    let replay = Replay::open(folder.path("y.ndjson")).unwrap();
    assert_eq!(replay.watch(NowQuery::new().place("weighbridge")).count(), 1);
    let saved_without = replay.follow(FollowQuery::new()).next().unwrap().unwrap_err();
    assert_eq!(saved_without.to_string(), "HTTP 404 no_data: the recording holds no visits: it was saved without them");
}

#[tokio::test]
async fn recording_messages_of_kinds_not_known() {
    let (fake, folder) = (FakeUnit::new(), Folder::new());
    fake.inject("live", 1, "event: odd_kind\ndata: {}\n\n");
    let path = folder.path("x.ndjson");
    let saved = client_of(&fake).record(&path, RecordQuery::new().messages(1)).await.unwrap();
    assert_eq!(json!(saved.kinds), json!({"odd_kind": 1}));
    assert_eq!(lines(&path)[1]["time"], Value::Null);
}

#[tokio::test(start_paused = true)]
async fn recording_for_some_seconds() {
    let (fake, folder) = (FakeUnit::new(), Folder::new());
    fake.publish("visit", json!({"visit": make_visit(json!({}))}));
    let quiet = || {
        let pieces = stream::iter([Ok(": hb\n\n".into())]).chain(stream::pending());
        reply(200, Body::of_pieces(pieces))
    };
    fake.reply("live", quiet());
    fake.reply("live", quiet());
    let unit = client_of(&fake);
    let some = RecordQuery::new().seconds(Duration::from_millis(50));
    assert_eq!(unit.record(folder.path("x.ndjson"), some).await.unwrap().messages, 0);
    // a recording that is dropped stays readable
    let dropped = unit.record(folder.path("y.ndjson.gz"), ());
    assert!(tokio::time::timeout(Duration::from_secs(1), dropped).await.is_err());
    assert_eq!(lines(&folder.path("y.ndjson.gz")).len(), 1);
    assert_eq!(Replay::open(folder.path("y.ndjson.gz")).unwrap().messages().len(), 0);
    // and so does one whose stream fails
    fake.fail("live", Failure::new().status(403).code("forbidden"));
    let refused = unit.record(folder.path("z.ndjson"), RecordQuery::new().seconds(Duration::from_secs(9))).await;
    assert_eq!(error(refused).code, ErrorCode::Forbidden);
    assert_eq!(lines(&folder.path("z.ndjson")).len(), 1);
    fake.fail("getRoot", Failure::new().status(403).code("forbidden"));
    assert_eq!(error(unit.record(folder.path("w.ndjson"), ()).await).code, ErrorCode::Forbidden);
    assert_eq!(folder.names(), ["x.ndjson", "y.ndjson.gz", "z.ndjson"]);
}

/// The time limit holds, even when messages come without a pause.
#[tokio::test]
async fn recording_messages_without_end() {
    let (fake, folder) = (FakeUnit::new(), Folder::new());
    fake.on_idle(|fake| {
        fake.forget(1);
        fake.publish("event", make_event("stopped", json!({})));
        Ok(())
    });
    let unit = client_of(&fake);
    let some = RecordQuery::new().seconds(Duration::from_millis(20));
    assert!(unit.record(folder.path("x.ndjson"), some).await.unwrap().messages > 0);
    let late = unit.wait_for("left", WaitQuery::new().timeout(Duration::from_millis(20))).await;
    assert_eq!(error(late).code, ErrorCode::Timeout);
    assert_eq!(fake.open_streams(), 0);
}

#[tokio::test]
async fn no_time_at_all() {
    let (fake, folder) = (FakeUnit::new(), Folder::new());
    let unit = client_of(&fake);
    let none = RecordQuery::new().seconds(Duration::ZERO);
    assert_eq!(unit.record(folder.path("x.ndjson"), none).await.unwrap().messages, 0);
    assert_eq!(lines(&folder.path("x.ndjson")).len(), 1);
    let late = unit.wait_for("left", WaitQuery::new().timeout(Duration::ZERO)).await;
    assert_eq!(error(late).message, "waited 0 s for a 'left' event");
    let asked: Vec<String> = fake.requests().into_iter().map(|seen| seen.operation).collect();
    assert_eq!(asked, ["getRoot", "listPlaces", "listStreams", "getAlignment"]);
}

#[tokio::test]
async fn a_save_that_nobody_waits_for_leaves_nothing_behind() {
    let (fake, folder) = (yard_unit(), Folder::new());
    let unit = client_of(&fake);
    for polls in [1, 5, 20] {
        let mut saving = Box::pin(unit.save(folder.path("x.ndjson.gz"), ()));
        for _ in 0..polls {
            assert!(futures::poll!(saving.as_mut()).is_pending());
        }
        drop(saving);
        assert_eq!(folder.names(), Vec::<String>::new());
    }
}

/// What was recorded so far can be read while the recording goes on.
#[tokio::test]
async fn every_line_is_handed_on_at_once() {
    for name in ["x.ndjson", "x.ndjson.gz"] {
        let (fake, folder, there) = (FakeUnit::new(), Folder::new(), Arc::new(Mutex::new(Vec::new())));
        let (path, seen) = (folder.path(name), Arc::clone(&there));
        fake.on_idle(move |fake| {
            let mut data = std::fs::read(&path).unwrap();
            if path.extension().unwrap() == "gz" {
                let mut unpacked = flate2::write::GzDecoder::new(Vec::new());
                unpacked.write_all(&data).unwrap();
                unpacked.flush().unwrap();
                data.clone_from(unpacked.get_ref());
            }
            let mut seen = seen.lock().unwrap();
            seen.push(data.split_inclusive(|byte| *byte == b'\n').count());
            fake.publish("event", make_event("stopped", json!({"id": format!("e{}", seen.len())})));
            Ok(())
        });
        let saved = client_of(&fake).record(folder.path(name), RecordQuery::new().messages(3)).await.unwrap();
        assert_eq!((saved.messages, &*there.lock().unwrap()), (3, &vec![1, 2, 3]), "{name}");
    }
}

/// The pipe fills halfway through a real packet. Its reader can finish only when another future on
/// this same runtime gets a turn. A watchdog drains the pipe even if the test fails.
#[cfg(unix)]
#[tokio::test(flavor = "current_thread")]
async fn a_slow_recording_write_leaves_the_runtime_responsive() {
    use std::io::{BufRead, BufReader};

    for cancel in [false, true] {
        let folder = Folder::new();
        let pipe = folder.path("record.ndjson");
        assert!(std::process::Command::new("mkfifo").arg(&pipe).status().unwrap().success());
        let (started, writing) = futures::channel::oneshot::channel();
        let (release, resume) = std::sync::mpsc::channel();
        let source = pipe.clone();
        let reader = std::thread::spawn(move || {
            let mut input = BufReader::new(std::fs::File::open(source).unwrap());
            input.read_until(b'\n', &mut Vec::new()).unwrap(); // the flushed header
            input.read_exact(&mut [0]).unwrap(); // the first byte of the packet
            started.send(()).unwrap();
            let responsive = resume.recv_timeout(Duration::from_secs(3)).is_ok();
            let mut rest = Vec::new();
            input.read_to_end(&mut rest).unwrap();
            assert!(rest.len() > 256 * 1024);
            responsive
        });
        let fake = FakeUnit::new();
        fake.on_idle(|fake| {
            fake.publish("event", make_event("stopped", json!({"id":"e", "detail":"x".repeat(512 * 1024)})));
            Ok(())
        });
        let unit = client_of(&fake);
        let recording = Box::pin(unit.record(pipe, RecordQuery::new().messages(1).kinds("event")));
        if cancel {
            assert!(matches!(
                futures::future::select(recording, writing).await,
                futures::future::Either::Right((Ok(()), _))
            ));
            let _ = release.send(());
        } else {
            let (recorded, ()) = futures::join!(recording, async {
                writing.await.unwrap();
                let _ = release.send(());
            });
            assert_eq!(recorded.unwrap().messages, 1);
        }
        assert!(reader.join().unwrap(), "a blocked packet write stopped the other future on this runtime");
    }
}
