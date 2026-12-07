//! The fake unit: that it answers and misbehaves as it says.

use std::collections::VecDeque;
use std::time::Duration;

use futures::StreamExt;
use pdigger_outdoors_sdk::testing::{Failure, FakeUnit, is_exhausted, make_event, make_visit, use_fake};
use pdigger_outdoors_sdk::transport::{Body, Headers, Request, Transport};
use pdigger_outdoors_sdk::{ErrorCode, OutdoorsClient, OutdoorsError, Recording, Visit};
use serde_json::{Value, json};

use crate::client::reply;
use crate::support::{
    VISIT, client_of, empty_unit, error, frames, headers, read, yard_builder, yard_file, yard_recording, yard_unit,
};

/// A reply of the fake.
struct Got {
    status: u16,
    headers: Headers,
    /// All of the body that came.
    text: String,
    /// How the body ended, if it did not end well.
    broke: Option<OutdoorsError>,
}

impl Got {
    fn json(&self) -> Value {
        serde_json::from_str(&self.text).unwrap()
    }

    /// The code and the field of an error.
    fn error(&self) -> (String, Value) {
        let error = &self.json()["error"];
        (error["code"].as_str().unwrap().to_owned(), error["field"].clone())
    }

    /// The ids of the items of a list.
    fn ids(&self) -> Vec<String> {
        self.json()["items"].as_array().unwrap().iter().map(|item| item["id"].as_str().unwrap().to_owned()).collect()
    }
}

async fn get_with(fake: &FakeUnit, path: &str, headers: Headers) -> Got {
    let request = Request::new(format!("http://fake/api/v3{path}"), headers);
    let mut reply = fake.send(request).await.unwrap();
    let mut got = Got { status: reply.status, headers: reply.headers, text: String::new(), broke: None };
    let mut bytes = Vec::new();
    while let Some(piece) = reply.body.next().await {
        match piece {
            Ok(piece) => bytes.extend_from_slice(&piece),
            Err(error) => got.broke = Some(error),
        }
    }
    got.text = String::from_utf8_lossy(&bytes).into_owned();
    got
}

async fn get(fake: &FakeUnit, path: &str) -> Got {
    get_with(fake, path, headers([])).await
}

#[tokio::test]
async fn parameters_are_checked() {
    let picture = format!("/visits/{VISIT}/picture?when=later");
    let long_id = format!("/events?visit={}", "x".repeat(97));
    let wrong = [
        ("/visits?color=red", "color"),
        ("/visits?place=weighbridge&place=x", "place"),
        ("/visits?place=weighbridge&place=loading-yard", "place"),
        ("/visits?place=", "place"),
        ("/visits?place=nowhere", "place"),
        ("/visits?stream=nothing", "stream"),
        ("/visits?kind=boat", "kind"),
        ("/visits?type=boat", "type"),
        ("/visits?load=full", "load"),
        ("/visits?state=gone", "state"),
        ("/visits?complete=yes", "complete"),
        ("/visits?min_s=-1", "min_s"),
        ("/visits?min_s=1.", "min_s"),
        ("/visits?zone=nowhere", "zone"),
        ("/visits?place=loading-yard&zone=scale", "zone"),
        ("/counts?zone=nowhere", "zone"),
        ("/counts?min_s=-1", "min_s"),
        ("/counts?kind=boat", "kind"),
        ("/visits?from=soon", "from"),
        ("/visits?from=2026-12-03&to=2026-12-01", "from"),
        ("/counts?from=2026-12-03&to=2026-12-01", "from"),
        ("/export?from=2026-12-03&to=2026-12-01", "from"),
        ("/visits?order=up", "order"),
        ("/visits?limit=0", "limit"),
        ("/visits?limit=201", "limit"),
        ("/visits?limit=x", "limit"),
        ("/visits?limit=0000000050", "limit"),
        ("/visits?min_s=0000000001.5", "min_s"),
        ("/visits?min_s=1.000000000000000000001", "min_s"),
        ("/streams/cam-a/frames/0000000000000001", "g"),
        ("/visits?cursor=abc", "cursor"),
        ("/visits?cursor=W10=", "cursor"),
        ("/visits?cursor=zz", "cursor"),
        ("/visits?cursor=%C3%A9", "cursor"),
        ("/visits?cursor=7b7d", "cursor"),
        ("/events?kind=odd", "kind"),
        ("/events?place=nowhere", "place"),
        ("/events?cursor=00", "cursor"),
        ("/counts?bucket=week", "bucket"),
        ("/counts?place=nowhere", "place"),
        ("/streams?kind=x", "kind"),
        ("/streams?place=x", "place"),
        ("/streams/cam-a/frames?layers=all", "layers"),
        ("/streams/cam-a/frames?layers=raw,raw", "layers"),
        ("/streams/cam-a/frames?every=x", "every"),
        ("/streams/cam-a/frames?limit=0", "limit"),
        ("/streams/cam-a/frames?cursor=0", "cursor"),
        ("/streams/cam-a/frames/x", "g"),
        ("/streams/cam-a/frames/latest?layers=x", "layers"),
        ("/streams/cam-a/live?max_s=3601", "max_s"),
        ("/streams/cam-a/live?layers=x", "layers"),
        ("/streams/cam-a/picture?at=soon", "at"),
        ("/live?kinds=visit,odd", "kinds"),
        ("/live?max_s=0", "max_s"),
        ("/live?max_s=3601", "max_s"),
        ("/live?since=soon", "since"),
        ("/live?place=x", "place"),
        ("/export?kinds=now", "kinds"),
        ("/export?place=x", "place"),
        (picture.as_str(), "when"),
        ("/visits/weighbridge-V000017/path?step=x", "step"),
        ("/places/weighbridge/now?kind=x", "kind"),
        ("/places/weighbridge/now?at=soon", "at"),
        ("/health?x=1", "x"),
        ("/health?x", "x"),
        ("/visits?place=loading-yard&stream=cam-a", "stream"),
        ("/events?place=weighbridge&stream=yard-a", "stream"),
        ("/live?place=loading-yard&stream=cam-a", "stream"),
        ("/visits?min_s=100000000.5", "min_s"),
        ("/counts?min_s=100000000.5", "min_s"),
        ("/streams/cam-a/frames?every=86400.5", "every"),
        ("/visits/weighbridge-V000017/path?step=3600.5", "step"),
        ("/events?visit=a%20b", "visit"),
        ("/events?visit=-a", "visit"),
        ("/events?visit=", "visit"),
        (long_id.as_str(), "visit"),
        // of two that are wrong, one is told: always the same one, as the unit does
        ("/visits?kind=boat&limit=0", "kind"),
        ("/visits?complete=yes&zone=nowhere", "zone"),
        ("/visits?order=up&complete=yes", "complete"),
        ("/events?kind=odd&limit=0", "kind"),
        ("/events?from=soon&limit=0", "limit"),
    ];
    let fake = yard_unit();
    for (path, field) in wrong {
        let got = get(&fake, path).await;
        assert_eq!((got.status, got.error()), (400, ("invalid_param".to_owned(), json!(field))), "{path}");
        assert_eq!(got.headers.get("x-om3-boot"), Some(fake.boot().as_str()));
    }
    for (path, words) in [
        ("/visits?complete=yes", "complete is true, false, not 'yes'"),
        ("/visits?place=weighbridge&zone=nowhere", "zone is queue, scale, not 'nowhere'"),
        ("/visits?place=weighbridge&place=", "place is given more than once"),
        ("/visits?place=", "place is empty"),
    ] {
        assert_eq!(get(&fake, path).await.json()["error"]["message"], words);
    }
}

#[tokio::test]
async fn parameters_at_the_edge() {
    let long_id = format!("/events?visit={}", "x".repeat(96));
    for path in [
        "/visits?place=weighbridge&stream=cam-a&min_s=100000000",
        "/events?place=loading-yard&stream=yard-a&visit=nothing.1:2-3_4@5",
        "/counts?min_s=100000000",
        "/counts?bucket=hour",
        "/visits?limit=000000050&min_s=000000001.000000",
        "/streams/cam-a/frames?every=86400",
        "/visits/weighbridge-V000017/path?step=3600",
        long_id.as_str(),
    ] {
        assert_eq!(get(&yard_unit(), path).await.status, 200, "{path}");
    }
    // so long after a stream began: only a stream has a beginning
    let after = |query: &str, offset: &str| format!("/visits?{query}from=%2B{offset}");
    assert_eq!(get(&yard_unit(), &after("stream=yard-a&", "00:10:00")).await.status, 200);
    for path in [after("", "00:10:00"), after("place=weighbridge&", "00:10:00"), after("stream=yard-a&", "00:00:60")] {
        assert_eq!(get(&yard_unit(), &path).await.error().1, "from", "{path}");
    }
}

#[tokio::test]
async fn what_is_not_there() {
    let picture = format!("/visits/{}/picture", VISIT.replace("17", "24"));
    let fake = yard_unit();
    for (path, code) in [
        ("/nothing", "not_found"),
        ("/visits/x/y/z", "not_found"),
        ("/visits/", "not_found"),
        ("/visits/nothing", "not_found"),
        ("/visits/nothing/path", "not_found"),
        ("/visits/nothing/picture", "not_found"),
        ("/streams/x", "not_found"),
        ("/streams/x/live", "not_found"),
        ("/streams/x/frames", "not_found"),
        ("/streams/x/frames/latest", "not_found"),
        ("/streams/x/picture", "not_found"),
        ("/places/x", "not_found"),
        ("/places/x/now", "not_found"),
        ("/places/x/alignment", "not_found"),
        ("/streams/cam-a/frames/7", "no_data"),
        ("/streams/cam-a/frames/000000000000001", "no_data"),
        ("/streams/cam-a/frames/latest", "no_data"),
        ("/streams/cam-a/picture?at=2020-01-01", "no_data"),
        ("/places/weighbridge/now?at=2020-01-01", "no_data"),
        (picture.as_str(), "no_data"),
    ] {
        let got = get(&fake, path).await;
        assert_eq!((got.status, got.error().0.as_str()), (404, code), "{path}");
    }
    let nothing = empty_unit(r#"{"schema":"om3-record-1","streams":[{"id":"x"}],"places":[{"id":"p"}]}"#);
    assert_eq!(get(&nothing, "/streams/x/picture").await.error().0, "no_data");
    assert_eq!(get(&nothing, "/counts").await.error().0, "no_data");
    assert_eq!(get(&nothing, "/visits?since=1").await.error().1, "since");
}

#[tokio::test]
async fn what_came_is_noted() {
    let fake = FakeUnit::new();
    assert_eq!(get(&fake, "").await.json()["api"], "pdigger-outdoors");
    get(&fake, "/nothing/%41").await;
    get(&fake, "/visits?place=weighbridge&from=2026-12-03T05%3A00%3A00%2B00:00&to=now+").await;
    let seen = fake.requests();
    assert_eq!((seen[0].operation.as_str(), seen[0].path.as_str()), ("getRoot", "/api/v3"));
    assert_eq!((seen[1].operation.as_str(), seen[1].path.as_str()), ("", "/api/v3/nothing/A"));
    let params = json!({"place": "weighbridge", "from": "2026-12-03T05:00:00+00:00", "to": "now "});
    assert_eq!(json!(seen[2].params), params);
    get(&fake, "/visits/100%/path").await;
    assert_eq!(fake.requests()[3].path, "/api/v3/visits/100%/path");
    get(&fake, "/visits/%+5%4z%41").await;
    assert_eq!(fake.requests()[4].path, "/api/v3/visits/%+5%4zA");
    assert_eq!(format!("{fake:?} {:?}", FakeUnit::default()), "FakeUnit(fake-boot-1) FakeUnit(fake-boot-1)");
    // an address without a scheme
    let odd = fake.send(Request::new("fake/api/v3/health", headers([]))).await.unwrap();
    assert_eq!(odd.status, 200);
}

#[tokio::test]
async fn cursors_belong_to_their_query() {
    let fake = yard_unit();
    let next = |got: &Got| got.json()["next"].as_str().unwrap().to_owned();
    let first = get(&fake, "/visits?limit=3&kind=vehicle").await;
    let second = get(&fake, &format!("/visits?limit=2&kind=vehicle&cursor={}", next(&first))).await;
    let all = get(&fake, "/visits?limit=5&kind=vehicle").await;
    assert_eq!([first.ids(), second.ids()].concat(), all.ids());
    let wrong = get(&fake, &format!("/visits?limit=3&kind=person&cursor={}", next(&first))).await;
    assert_eq!(wrong.json()["error"]["message"], "this cursor belongs to another query");
    let wrong = get(&fake, &format!("/events?cursor={}", next(&first))).await;
    assert_eq!(wrong.error().1, "cursor");
    let down = get(&fake, "/visits?limit=3&order=desc").await;
    let more = get(&fake, &format!("/visits?limit=3&order=desc&cursor={}", next(&down))).await;
    assert_eq!([down.ids(), more.ids()].concat(), get(&fake, "/visits?limit=6&order=desc").await.ids());
    let all = get(&fake, "/events?from=2026-12-03&limit=200").await.json();
    assert_eq!((&all["next"], &all["from"]), (&Value::Null, &json!("2026-12-03T00:00:00.000Z")));
    // a page keeps the stretch of time that was asked for, whatever comes meanwhile
    let hour = "/visits?limit=1&from=-1h&to=now";
    let first = get(&fake, hour).await;
    fake.close_visit(make_visit(json!({"id": "new", "start": "2026-12-03T08:00:00Z", "end": "2026-12-03T08:01:00Z"})));
    let second = get(&fake, &format!("{hour}&cursor={}", next(&first))).await.json();
    assert_eq!((&second["from"], &second["to"]), (&first.json()["from"], &first.json()["to"]));
    // frames
    let fake = yard_builder().frames("cam-a", &frames()).build();
    let first = get(&fake, "/streams/cam-a/frames?limit=20").await.json();
    let rest = format!("/streams/cam-a/frames?limit=20&cursor={}", first["next"].as_str().unwrap());
    let rest = get(&fake, &rest).await.json();
    assert_eq!((rest["items"].as_array().unwrap().len(), &rest["next"]), (5, &Value::Null));
    assert_eq!(rest["items"][0]["g"], 26361);
    assert!(rest["items"][0].get("raw").is_none());
}

#[tokio::test]
async fn stored_frames() {
    let fake = yard_builder().frames("cam-a", &frames()).build();
    for g in [26341, 26350, 26365] {
        assert_eq!(get(&fake, &format!("/streams/cam-a/frames/{g}")).await.json()["g"], g);
    }
    assert_eq!(get(&fake, "/streams/cam-a/frames/026350").await.json()["g"], 26350);
    assert_eq!(get(&fake, "/streams/cam-a/frames/latest").await.json()["g"], 26365);
    assert_eq!(get(&fake, "/streams/cam-a/frames/26366").await.error().0, "no_data");
    // 200 ms from frame to frame: a time between them may be missed by 1 ms
    for (every, count) in [("0", 25), ("0.2", 25), ("0.201", 25), ("0.202", 13), ("0.401", 13), ("0.402", 9)] {
        let kept = get(&fake, &format!("/streams/cam-a/frames?every={every}")).await.json();
        assert_eq!(kept["items"].as_array().unwrap().len(), count, "{every}");
    }
}

/// Only those that are asked for, and then also that there is none.
#[tokio::test]
async fn layers_of_frames() {
    let mut plain = frames().swap_remove(0);
    plain.as_object_mut().unwrap().remove("raw");
    let fake = yard_builder().frames("cam-a", &frames()[..1]).frames("cam-b", &[plain]).build();
    let raw = async |of: &str| get(&fake, &format!("/streams/{of}")).await.json().get("raw").cloned();
    let sent = frames()[0]["raw"].clone();
    assert_eq!(raw("cam-a/frames/latest?layers=raw").await, Some(sent.clone()));
    assert_eq!(raw("cam-a/frames/26341?layers=clean,raw").await, Some(sent));
    assert_eq!(raw("cam-b/frames/latest?layers=raw").await, Some(Value::Null));
    for path in ["cam-a/frames/latest", "cam-a/frames/latest?layers=clean", "cam-b/frames/latest"] {
        assert_eq!(raw(path).await, None, "{path}");
    }
}

/// The numbers of the frames of a reply.
fn numbers(got: &Got) -> Vec<i64> {
    got.json()["items"].as_array().unwrap().iter().map(|frame| frame["g"].as_i64().unwrap()).collect()
}

/// A frame with another number and time.
fn frame(g: i64, time: &str) -> Value {
    let mut frame = frames().swap_remove(0);
    (frame["g"], frame["time"]) = (g.into(), time.into());
    frame
}

#[tokio::test]
async fn only_stored_frames_are_told() {
    let fake = yard_builder().frames("cam-a", &frames()[..3]).stored_frames(2).build();
    let one = async |g: &str| get(&fake, &format!("/streams/cam-a/frames/{g}")).await.json()["g"].as_i64();
    assert_eq!((one("26341").await, one("26342").await, one("26343").await), (Some(26341), Some(26342), None));
    assert_eq!(one("latest").await, Some(26342));
    // a frame that is added is stored, and is the latest, whatever its number
    fake.add_frame("cam-a", frame(5, "2026-12-03T06:57:00Z"));
    fake.add_frame("cam-a", frame(6, "2026-12-03T06:57:00Z"));
    assert_eq!(one("latest").await, Some(6));
    assert_eq!(numbers(&get(&fake, "/streams/cam-a/frames").await), [26341, 26342, 5, 6]);
}

#[tokio::test]
async fn frames_as_far_apart_as_asked() {
    let all: Vec<Value> = (0..6).map(|n| frame(n, &format!("2026-12-03T05:30:0{n}.000Z"))).collect();
    let fake = yard_builder().frames("cam-a", &all).build();
    assert_eq!(numbers(&get(&fake, "/streams/cam-a/frames?every=2").await), [0, 2, 4]);
}

#[tokio::test]
async fn pages_stay_within_the_interval() {
    let fake = yard_builder().frames("cam-a", &frames()).build();
    let until = frames()[20]["time"].as_str().unwrap().to_owned();
    for path in [
        "/events?from=2026-12-03T05:20:00Z&to=2026-12-03T05:40:00Z".to_owned(),
        format!("/streams/cam-a/frames?to={until}"),
    ] {
        let whole = get(&fake, &format!("{path}&limit=200")).await.json();
        let mut page = get(&fake, &format!("{path}&limit=2")).await.json();
        let mut items = page["items"].as_array().unwrap().clone();
        let mut pages = 1;
        while let Some(next) = page["next"].as_str() {
            page = get(&fake, &format!("{path}&limit=2&cursor={next}")).await.json();
            items.extend(page["items"].as_array().unwrap().clone());
            pages += 1;
        }
        assert_eq!((json!(items), pages > 3), (whole["items"].clone(), true), "{path}");
    }
}

#[tokio::test]
async fn what_a_reply_is() {
    let fake = yard_builder().frames("cam-a", &frames()[..3]).build();
    let picture = format!("/visits/{VISIT}/picture");
    for (path, kind) in [
        ("/", "application/json"),
        ("/live", "text/event-stream"),
        ("/streams/cam-a/live", "text/event-stream"),
        ("/export", "application/x-ndjson"),
        (picture.as_str(), "image/jpeg"),
        ("/streams/cam-a/picture", "image/jpeg"),
    ] {
        assert_eq!(get(&fake, path).await.headers.get("Content-Type"), Some(kind), "{path}");
    }
    let limits = json!({"page": 200, "page_default": 50, "live_s": 3600});
    assert_eq!(get(&fake, "/").await.json()["limits"], limits);
}

#[tokio::test]
async fn what_the_metrics_say() {
    let lines = [
        "# TYPE outdoors_visits gauge",
        "outdoors_visits 19",
        "outdoors_stream_live{stream=\"cam-a\"} 1",
        "outdoors_stream_live{stream=\"cam-b\"} 1",
        "outdoors_stream_live{stream=\"cam-c\"} 0",
        "outdoors_stream_live{stream=\"yard-a\"} 0",
        "outdoors_stream_live{stream=\"gate-a\"} 1",
        "outdoors_stream_live{stream=\"gate-b\"} 0",
    ];
    assert_eq!(get(&yard_unit(), "/metrics").await.text.lines().collect::<Vec<_>>(), lines);
}

/// Ten seconds before the first and after the newest data there still is a picture: the nearest one.
#[test]
fn a_person_is_of_the_type_human() {
    let said = |given: Value| {
        let visit = make_visit(given);
        (visit["type"].clone(), visit["label"].clone())
    };
    assert_eq!(said(json!({})), (json!("semi_trailer"), json!("Semi-trailer")));
    assert_eq!(said(json!({"kind": "person"})), (json!("human"), json!("Person")));
    assert_eq!(said(json!({"kind": "person", "type": null})), (Value::Null, json!("Vehicle")));
    assert_eq!(said(json!({"kind": "vehicle", "type": "car"})), (json!("car"), json!("Car")));
}

#[tokio::test]
async fn when_there_are_pictures() {
    let fake = FakeUnit::new();
    fake.close_visit(make_visit(json!({})));
    for (at, time) in [
        ("05:31:10", Some("05:31:20")),
        ("05:31:09.999", None),
        ("05:33:00", Some("05:33:00")),
        ("05:34:12", Some("05:34:02")),
        ("05:34:12.001", None),
    ] {
        let picture = get(&fake, &format!("/streams/cam-a/picture?at=2026-12-03T{at}Z")).await;
        let time = time.map(|time| format!("2026-12-03T{time}.000Z"));
        assert_eq!(picture.headers.get("X-OM3-Time"), time.as_deref(), "{at}");
        assert_eq!(picture.status, if time.is_some() { 200 } else { 404 }, "{at}");
    }
}

/// The random part of the waits is the same in every run of a test.
#[tokio::test]
async fn waits_that_are_always_the_same() {
    let waits = [220_827_702, 215_763_999].map(Duration::from_nanos);
    let fake = FakeUnit::new();
    fake.disconnect("getRoot", 2);
    client_of(&fake).api.get_root().await.unwrap();
    assert_eq!(fake.slept(), waits);
    let fake = FakeUnit::new();
    let _using = use_fake(&fake);
    fake.disconnect("getRoot", 2);
    OutdoorsClient::new(()).unwrap().api.get_root().await.unwrap();
    assert_eq!(fake.slept(), waits);
}

#[tokio::test]
async fn a_busy_unit_says_when_to_come_back() {
    for (retry_ms, seconds) in
        [(None, None), (Some(0), Some("1")), (Some(1), Some("1")), (Some(1000), Some("1")), (Some(1001), Some("2"))]
    {
        let fake = FakeUnit::new();
        fake.fail(
            "listVisits",
            Failure { status: Some(429), code: Some("busy".to_owned()), retry_ms, ..Failure::new() },
        );
        let reply = get(&fake, "/visits").await;
        assert_eq!((reply.status, reply.headers.get("Retry-After")), (429, seconds), "{retry_ms:?}");
        assert_eq!(reply.json()["error"]["retry_ms"], json!(retry_ms));
        assert_eq!(get(&fake, "/visits").await.status, 200);
    }
}

#[tokio::test]
async fn what_is_there_without_asking_for_more() {
    let sixty: Vec<Value> = (0..60).map(|g| frame(g, "2026-12-03T05:30:00Z")).collect();
    let fake = yard_builder().frames("cam-a", &sixty).build();
    assert_eq!(numbers(&get(&fake, "/streams/cam-a/frames").await), (0..50).collect::<Vec<_>>());
    let sixty = FakeUnit::new();
    for n in 0..60 {
        let time = format!("2026-12-03T08:00:{n:02}Z");
        sixty.add_visit(make_visit(json!({"id": format!("v{n:02}"), "start": time, "end": time})));
        sixty.publish("event", make_event("stopped", json!({"id": format!("e{n:02}"), "time": time})));
    }
    for path in ["/visits", "/events"] {
        // a page that has them all is the last one
        for (limit, found, more) in [("", 50, true), ("?limit=60", 60, false), ("?limit=59", 59, true)] {
            let page = get(&sixty, &format!("{path}{limit}")).await;
            assert_eq!((page.ids().len(), page.json()["next"].is_string()), (found, more), "{path}{limit}");
        }
    }
    let empty = empty_unit(r#"{"schema":"om3-record-1"}"#);
    let reply = get(&empty, "/visits?from=now").await;
    assert_eq!((reply.status, reply.error().0.as_str()), (404, "no_data"));
    let hour = "/export?from=2026-12-03T05:00:00Z&to=2026-12-03T06:00:00Z";
    let export = get(&fake, hour).await.text;
    let header: Value = serde_json::from_str(export.lines().next().unwrap()).unwrap();
    let wanted = (json!("2026-12-03T05:00:00.000Z"), json!("2026-12-03T06:00:00.000Z"));
    assert_eq!((header["from"].clone(), header["to"].clone()), wanted);
}

/// The brief of a place's alignment is in its picture, unless the picture has one.
#[tokio::test]
async fn the_newest_picture_of_a_place() {
    let nothing = json!({
        "place": "p", "time": null, "objects": [], "vehicles": 0, "people": 0, "alignment": null, "live": false,
        "age_s": null,
    });
    let unknown = empty_unit(r#"{"schema":"om3-record-1","places":[{"id":"p"}]}"#);
    assert_eq!(get(&unknown, "/places/p/now").await.json(), nothing);
    let fake = FakeUnit::new();
    let path = "/places/weighbridge/now";
    let brief = json!({"state": "aligned", "text": "2 cameras agree within 0.6 m."});
    assert_eq!(get(&fake, path).await.json()["alignment"], brief);
    fake.publish("alignment", json!({"place": "weighbridge", "state": "weak", "text": "few views", "streams": []}));
    let brief = json!({"state": "weak", "text": "few views"});
    assert_eq!(get(&fake, path).await.json()["alignment"], brief);
    let mut now = json!({"place": "weighbridge", "time": "2026-12-03T05:00:00Z", "objects": []});
    fake.publish("now", now.clone());
    assert_eq!(get(&fake, path).await.json()["alignment"], brief);
    now["alignment"] = json!({"state": "aligned"});
    now["time"] = "2026-12-03T05:00:01Z".into();
    fake.publish("now", now);
    assert_eq!(get(&fake, path).await.json()["alignment"], json!({"state": "aligned"}));
}

#[tokio::test]
async fn an_interval_takes_in_both_its_ends_but_no_midnight() {
    let names = ["a", "b", "c", "d"];
    let times = ["2T23:00:00.000", "2T23:59:59.500", "3T00:00:00.000", "3T00:00:00.500"];
    let times = times.map(|time| format!("2026-12-0{time}Z"));
    let stream = json!({"id": "cam-a", "place": "weighbridge"});
    let mut lines = vec![json!({"schema": "om3-record-1", "streams": [stream], "places": [{"id": "weighbridge"}]})];
    let mut frames = Vec::new();
    for (n, time) in times.iter().enumerate() {
        let event = make_event("stopped", json!({"id": names[n], "time": time}));
        lines.push(json!({"id": n + 1, "time": time, "kind": "event", "data": event}));
        frames.push(json!({"stream": "cam-a", "g": n, "time": time, "objects": []}));
    }
    let recording = Recording::of_lines(lines.iter().map(Value::to_string)).unwrap();
    let fake = FakeUnit::builder().recording(recording).frames("cam-a", &frames).build();
    for (from, to, found) in [
        ("", "", "abcd"),
        ("2026-12-02T23:59:59.500Z", "2026-12-03T00:00:00.500Z", "bcd"),
        ("2026-12-02T23:59:59.501Z", "2026-12-03T00:00:00.499Z", "c"),
        ("2026-12-03T00:00:00.500Z", "2026-12-03T00:00:00.500Z", "d"),
        ("", "2026-12-02", "ab"),
        ("2026-12-03", "", "cd"),
    ] {
        let given = [("from", from), ("to", to)].into_iter().filter(|(_, time)| !time.is_empty());
        let query = given.map(|(name, time)| format!("{name}={time}")).collect::<Vec<_>>().join("&");
        let export = get(&fake, &format!("/export?{query}")).await.text;
        let lines = export.lines().skip(1).map(|line| serde_json::from_str::<Value>(line).unwrap());
        assert_eq!(lines.map(|line| line["data"]["id"].as_str().unwrap().to_owned()).collect::<String>(), found);
        assert_eq!(get(&fake, &format!("/events?{query}")).await.ids().concat(), found, "{query}");
        let kept = get(&fake, &format!("/streams/cam-a/frames?{query}")).await.json();
        let kept = kept["items"].as_array().unwrap().iter().map(|frame| names[frame["g"].as_u64().unwrap() as usize]);
        assert_eq!(kept.collect::<String>(), found, "{query}");
    }
}

#[tokio::test]
async fn paths_of_visits() {
    let points = [
        json!({"time": "2026-12-03T05:31:20Z", "x": 1}),
        json!({"time": "2026-12-03T05:31:21Z"}),
        json!({"time": "2026-12-03T05:31:22.5Z"}),
        json!("no point"),
    ];
    let fake = yard_builder().path(VISIT, &points).build();
    let count = |got: Got| got.json()["points"].as_array().unwrap().len();
    assert_eq!(count(get(&fake, &format!("/visits/{VISIT}/path")).await), 3);
    // the last point is always there
    for (step, points) in [("0", 3), ("1", 3), ("1.5", 2), ("2", 2), ("2.5", 2), ("2.6", 2)] {
        assert_eq!(count(get(&fake, &format!("/visits/{VISIT}/path?step={step}")).await), points, "{step}");
    }
    let seconds = [0, 1, 2, 3, 4].map(|second| json!({"time": format!("2026-12-03T05:31:2{second}Z")}));
    let fake = yard_builder().path(VISIT, &seconds).build();
    for (step, points) in [("1", 5), ("2", 3), ("3", 3), ("0.0005", 5)] {
        assert_eq!(count(get(&fake, &format!("/visits/{VISIT}/path?step={step}")).await), points, "{step}");
    }
    let fake = FakeUnit::new();
    fake.add_visit(make_visit(json!({"id": "x", "place": "elsewhere", "end": null})));
    let path = get(&fake, "/visits/x/path").await.json();
    assert_eq!((&path["units"], path["points"][0]["cameras"].clone()), (&Value::Null, json!(["cam-a"])));
}

#[tokio::test]
async fn what_a_fake_is_made_of() {
    let text = read(yard_file());
    let of_lines = FakeUnit::of(Recording::of_lines(text.lines()).unwrap());
    let all = get(&of_lines, "/visits").await;
    assert_eq!(all.json(), get(&FakeUnit::of(yard_recording()), "/visits").await.json());
    assert_eq!(get(&FakeUnit::of(Recording::default()), "/").await.json()["unit"]["id"], "yard-unit");
    let stored = async |n: usize| get(&yard_builder().stored(n).build(), "/visits").await.ids().len();
    assert_eq!((stored(3).await, stored(1000).await), (2, 19));
    let plain = empty_unit(r#"{"schema":"om3-record-1","time":"2026-12-03T05:00:00Z"}"#);
    let root = get(&plain, "/").await.json();
    assert_eq!((&root["time"], &root["model"]), (&json!("2026-12-03T05:00:00.000Z"), &Value::Null));
    assert_eq!(get(&FakeUnit::new(), "/").await.json()["time"], "2026-12-03T05:30:00.000Z");
    assert_eq!(get(&FakeUnit::new(), "/").await.json()["model"]["name"], "fake-model");
    let health = get(&yard_unit(), "/health").await.json();
    assert_eq!(
        (&health["streams"]["cam-c"]["state"], &health["places"]["north-gate"]["alignment"]),
        (&json!("no_signal"), &json!("learning"))
    );
    let document = get(&yard_unit(), "/openapi.json").await.json();
    assert_eq!(document["paths"]["/visits/{visit}"]["get"]["operationId"], "getVisit");
    let builder = yard_builder().stored(3);
    assert!(format!("{builder:?}").contains("stored: Some(3)"));
}

#[tokio::test]
async fn numbers_of_the_log() {
    let fake = FakeUnit::new();
    let now = json!({"place": "weighbridge", "time": "2026-12-03T05:00:00Z", "objects": []});
    assert_eq!(fake.publish("now", now), None);
    assert_eq!(fake.publish("odd", json!({})), None);
    assert_eq!(fake.close_visit(make_visit(json!({}))), Some(1));
    assert_eq!(fake.publish("event", make_event("stopped", json!({}))), Some(2));
    assert!(!fake.advance());
    let one = yard_builder().stored(0).build();
    assert!(one.advance());
    assert_eq!(get(&one, "/visits").await.ids().len(), 1);
}

/// The events of a stream until the fake has nothing left, or the stream breaks.
async fn events_with(fake: &FakeUnit, path: &str, headers: Headers) -> Vec<(String, Value)> {
    let got = get_with(fake, path, headers).await;
    assert!(got.broke.is_none_or(|error| is_exhausted(&error) || error.code == ErrorCode::Transport));
    let field = |event: &str, name: &str| {
        event.lines().find_map(|line| line.strip_prefix(name)).map(str::to_owned).unwrap_or_default()
    };
    let events = got.text.split("\n\n").filter(|event| event.contains("data: "));
    events.map(|event| (field(event, "event: "), serde_json::from_str(&field(event, "data: ")).unwrap())).collect()
}

async fn events(fake: &FakeUnit, path: &str) -> Vec<(String, Value)> {
    events_with(fake, path, headers([])).await
}

async fn kinds_with(fake: &FakeUnit, path: &str, headers: Headers) -> Vec<String> {
    events_with(fake, path, headers).await.into_iter().map(|(kind, _)| kind).collect()
}

async fn kinds(fake: &FakeUnit, path: &str) -> Vec<String> {
    kinds_with(fake, path, headers([])).await
}

#[tokio::test]
async fn where_a_log_goes_on() {
    let fake = FakeUnit::new();
    for n in 1..7 {
        let event = json!({"id": format!("e{n}"), "time": format!("2026-12-03T05:0{n}:00.000Z")});
        fake.publish("event", make_event("stopped", event));
    }
    let (hello, gap, event) = ("hello", "gap", "event");
    let since = async |since: &str| kinds(&fake, &format!("/live?kinds=event&since={since}")).await;
    let after = async |id: &str| kinds_with(&fake, "/live?kinds=event", headers([("Last-Event-ID", id)])).await;
    assert_eq!(kinds(&fake, "/live?kinds=event").await, [hello]);
    assert_eq!(since("2026-12-03T05:04:00Z").await, [hello, event, event, event]);
    assert_eq!(since("now").await, [hello, event]);
    assert_eq!(since("2026-12-04").await, [hello]);
    assert_eq!(after("4").await, [hello, event, event]);
    assert_eq!(after("6").await, [hello]);
    assert_eq!(after("7").await, [hello, gap]);
    assert_eq!(after("99").await, [hello, gap]);
    fake.forget(0);
    assert_eq!(after("0").await[..2], [hello, event]);
    fake.forget(1);
    assert_eq!(since("2026-12-03T05:01:00Z").await[..3], [hello, gap, event]);
    assert_eq!(after("1").await[..2], [hello, event]);
    fake.forget(2);
    let missed = events_with(&fake, "/live?kinds=event", headers([("Last-Event-ID", "2")])).await;
    assert_eq!(missed[1], (gap.to_owned(), json!({"missed": 1})));
    assert_eq!(after("3").await, [hello, event, event, event]);
    assert_eq!(since("2026-12-03T05:01:00Z").await, [hello, gap, event, event, event]);
    assert_eq!(since("2026-12-03T05:04:00Z").await, [hello, event, event, event]);
    fake.forget(99);
    assert_eq!(since("2026-12-03T05:04:00Z").await, [hello, gap]);
    fake.forget(1);
    for wrong in ["x", "", "-1", "0000000000000000001"] {
        let wrong = get_with(&fake, "/live", headers([("Last-Event-ID", wrong)])).await;
        assert_eq!(wrong.error().1, "Last-Event-ID");
    }
    assert_eq!(after("000000000000000006").await, [hello]);
    fake.restart(false);
    assert_eq!(fake.boot(), "fake-boot-2");
    assert_eq!(after("99").await, [hello, gap]);
    let odd = empty_unit(r#"{"schema":"om3-record-1","boot":"odd"}"#);
    odd.publish("event", make_event("stopped", json!({})));
    odd.restart(true);
    assert_eq!((odd.boot().as_str(), odd.publish("event", make_event("stopped", json!({})))), ("odd-2", Some(1)));
    let number = empty_unit(r#"{"schema":"om3-record-1","boot":"odd-x"}"#);
    number.restart(false);
    assert_eq!(number.boot(), "odd-x-2");
}

/// Of the stored messages only those since then, of the new ones all, whatever their times.
#[tokio::test]
async fn messages_that_are_not_in_the_order_of_their_times() {
    let fake = FakeUnit::new();
    let publish = |fake: &FakeUnit, minute: u8| {
        let time = format!("2026-12-03T05:{minute:02}:00Z");
        let event = make_event("stopped", json!({"id": minute.to_string(), "time": time}));
        fake.publish_at(time.parse().unwrap(), "event", event);
    };
    for minute in [10, 1, 11, 3] {
        publish(&fake, minute);
    }
    let mut late = Some(2);
    fake.on_idle(move |fake| {
        late.take().into_iter().for_each(|minute| publish(fake, minute));
        Ok(())
    });
    let came = events(&fake, "/live?kinds=event&since=2026-12-03T05:05:00Z").await;
    let ids = came.iter().filter_map(|(_, data)| data["id"].as_str()).collect::<Vec<_>>();
    assert_eq!(ids, ["10", "11", "2"]);
}

#[tokio::test]
async fn a_stream_since_a_moment_still_to_come() {
    let fake = FakeUnit::new();
    fake.publish("event", make_event("stopped", json!({"id": "before"})));
    let mut after = Some(make_event("stopped", json!({"id": "after"})));
    fake.on_idle(move |fake| {
        if let Some(event) = after.take() {
            fake.publish_at("2026-12-05T00:00:00Z".parse().unwrap(), "event", event);
        }
        Ok(())
    });
    let seen = events(&fake, "/live?kinds=event&since=2026-12-04").await;
    assert_eq!(seen[1..].iter().map(|(_, data)| data["id"].clone()).collect::<Vec<_>>(), ["after"]);
    let export = get(&fake, "/export").await.text;
    let last: Value = serde_json::from_str(export.lines().next_back().unwrap()).unwrap();
    assert_eq!(last["time"], "2026-12-05T00:00:00.000Z");
}

#[tokio::test]
async fn a_unit_that_was_wiped() {
    let fake = yard_unit();
    fake.restart(true);
    let export = get(&fake, "/export").await.text;
    assert_eq!((export.lines().count(), get(&fake, "/visits").await.ids().len()), (1, 0));
    assert_eq!(kinds_with(&fake, "/live?kinds=event", headers([("Last-Event-ID", "0")])).await, ["hello"]);
}

/// Streams and exports come in pieces of so many bytes.
#[tokio::test]
async fn pieces() {
    for path in ["/live", "/export"] {
        let request = || Request::new(format!("http://fake/api/v3{path}"), headers([]));
        let mut whole = Vec::new();
        for chunk in [None, Some(7)] {
            let builder = yard_builder().stored(3);
            let fake = chunk.map_or(builder.clone(), |chunk| builder.chunk(chunk)).build();
            let reply = fake.send(request()).await.unwrap();
            let pieces = reply.body.filter_map(async |piece| piece.ok()).collect::<Vec<_>>().await;
            let longest = pieces.iter().map(|piece| piece.len()).max().unwrap();
            assert!(chunk.map_or(longest > 100, |chunk| longest == chunk), "{path}: {longest}");
            whole.push(pieces.concat());
        }
        assert_eq!(whole[0], whole[1]);
    }
}

#[tokio::test]
async fn what_a_stream_of_messages_is_asked_for() {
    let mut there = kinds(&yard_builder().stored(0).build(), "/live?stream=cam-c").await;
    there.sort();
    there.dedup();
    assert_eq!(there, ["alignment", "event", "hello", "now", "stream", "visit"]);
    let of_gate = events(&yard_builder().stored(0).build(), "/live?place=north-gate&kinds=event,alignment").await;
    assert!(of_gate.len() > 2 && of_gate[1..].iter().all(|(_, data)| data["place"] == "north-gate"));
    let hello = json!({"boot": "fake-boot-1", "id": 0, "time": "2026-12-03T05:30:00.000Z", "replayed_from": null});
    let nothing = events(&FakeUnit::new(), "/live?stream=cam-a&kinds=visit,alignment").await;
    assert_eq!(nothing, [("hello".to_owned(), hello)]);
    // of one stream, since a moment
    let fake = FakeUnit::new();
    for stream in ["cam-b", "cam-a"] {
        let event = json!({"stream": stream, "time": "2026-12-03T05:32:00.000Z"});
        fake.publish("event", make_event("crossed", event));
        fake.publish("stream", json!({"id": stream, "place": "weighbridge"}));
    }
    let seen = events(&fake, "/live?stream=cam-a&since=2026-12-03").await;
    assert_eq!(seen[0].1["replayed_from"], "2026-12-03T00:00:00.000Z");
    let of_a = |kind: &str, key: &str| {
        seen.iter().filter(|(of, _)| of == kind).map(|(_, data)| data[key].clone()).collect::<Vec<_>>()
    };
    assert_eq!((of_a("stream", "id"), of_a("event", "stream")), (vec![json!("cam-a")], vec![json!("cam-a")]));
    // a place's newest picture comes first
    let first = events(&yard_unit(), "/live?kinds=now&place=weighbridge").await;
    assert_eq!((first[1].0.as_str(), &first[1].1["live"], &first[1].1["age_s"]), ("now", &json!(true), &json!(0.5)));
    let of_recording = events(&yard_unit(), "/live?kinds=now&place=loading-yard").await;
    assert_eq!((&of_recording[1].1["live"], &of_recording[1].1["age_s"]), (&json!(false), &Value::Null));
}

#[tokio::test]
async fn messages_that_come_when_nothing_is_left() {
    let fake = FakeUnit::new();
    let mut to_do: VecDeque<(&str, Value)> = VecDeque::from([
        ("now", json!({"place": "weighbridge", "time": "2026-12-03T05:00:00Z", "objects": []})),
        ("alignment", json!({"place": "weighbridge", "state": "aligned", "streams": [{"stream": "cam-a"}]})),
        ("visit", json!({"visit": make_visit(json!({"cameras": null}))})),
        ("visit", json!({"visit": make_visit(json!({"id": "b"}))})),
        ("event", make_event("stopped", json!({"stream": "cam-b"}))),
        ("stream", json!({"id": "cam-b"})),
        ("event", make_event("stopped", json!({"stream": "cam-a"}))),
    ]);
    fake.on_idle(move |fake| {
        if let Some((kind, data)) = to_do.pop_front() {
            fake.publish(kind, data);
        }
        Ok(())
    });
    assert_eq!(kinds(&fake, "/live?stream=cam-a").await, ["hello", "now", "alignment", "visit", "event"]);
}

#[tokio::test]
async fn live_frames_wait_for_more() {
    let fake = yard_builder().frames("cam-a", &frames()[..1]).build();
    let mut more: VecDeque<Value> = frames()[1..3].iter().cloned().collect();
    fake.on_idle(move |fake| {
        if let Some(frame) = more.pop_front() {
            fake.add_frame("cam-a", frame);
        }
        Ok(())
    });
    let live = events(&fake, "/streams/cam-a/live").await;
    assert_eq!(live[0].1["name"], "Gatehouse");
    assert_eq!(live[1..].iter().map(|(_, data)| data["g"].clone()).collect::<Vec<_>>(), [26342, 26343]);
    // a stream that had no frames yet
    let mut more: VecDeque<Value> = frames()[1..3].iter().cloned().collect();
    fake.on_idle(move |fake| {
        more.pop_front().into_iter().for_each(|frame| fake.add_frame("cam-c", frame));
        Ok(())
    });
    let live = events(&fake, "/streams/cam-c/live").await;
    assert_eq!(live[1..].iter().map(|(_, data)| data["g"].clone()).collect::<Vec<_>>(), [26342, 26343]);
    fake.add_frame("cam-b", json!("no frame"));
    assert_eq!(get(&fake, "/streams/cam-b/frames").await.json()["items"], json!([]));
    fake.on_idle(|_| Err(OutdoorsError::new(ErrorCode::Transport, "that is all")));
    assert_eq!(get(&fake, "/streams/cam-a/live").await.broke.unwrap().message, "that is all");
}

#[tokio::test]
async fn live_frames() {
    let fake = yard_builder().frames("cam-a", &frames()[..3]).stored_frames(1).build();
    let live = events(&fake, "/streams/cam-a/live?layers=raw").await;
    assert_eq!(live.iter().map(|(kind, _)| kind.as_str()).collect::<Vec<_>>(), ["stream", "frame", "frame"]);
    assert_eq!(live[1].1["raw"]["schema"], "om1l1");
    assert_eq!(kinds(&fake, "/streams/cam-b/live").await, ["stream"]);
    let ended = get(&fake, "/streams/cam-b/live").await.broke.unwrap();
    assert!(is_exhausted(&ended));
    assert_eq!(ended.message, "the live frames of cam-b has nothing left to send");
}

#[tokio::test]
async fn streams_that_break() {
    let fake = FakeUnit::new();
    fake.break_after("live", 1, 1);
    fake.bye_after("live", 1, 1, "shutdown");
    assert_eq!(kinds(&fake, "/live").await, ["hello"]);
    assert_eq!(events(&fake, "/live").await[1], ("bye".to_owned(), json!({"reason": "shutdown"})));
    let nothing_left = get(&fake, "/live").await.broke.unwrap();
    assert_eq!(nothing_left.to_string(), "fake_exhausted: the live stream has nothing left to send");
    assert!(!is_exhausted(&OutdoorsError::new(ErrorCode::Transport, "x")));
}

#[test]
#[should_panic(expected = "no operation 'nothing'")]
fn an_operation_that_is_none() {
    FakeUnit::new().fail("nothing", ());
}

#[test]
#[should_panic(expected = "message: no 'visit'")]
fn a_message_that_is_none() {
    FakeUnit::new().publish("visit", json!({}));
}

#[test]
#[should_panic(expected = "Visit: no 'id'")]
fn a_visit_that_is_none() {
    FakeUnit::new().add_visit(json!({}));
}

#[test]
fn visits_and_events_to_test_with() {
    let (start, end) = ("2026-12-03T05:00:00Z", "2026-12-03T05:10:00Z");
    let whole = make_visit(json!({"start": start, "end": end, "cameras": ["cam-a", "cam-b"]}));
    let sighting = |of: &str| (whole[of]["time"].clone(), whole[of]["stream"].clone(), whole[of]["seen"].clone());
    assert_eq!(sighting("arrived"), (json!(start), json!("cam-a"), json!(true)));
    assert_eq!(sighting("left"), (json!(end), json!("cam-b"), json!(true)));
    assert_eq!(whole["duration_s"], 600.0);
    assert_eq!(make_visit(json!({"end": null}))["left"], Value::Null);
    let view = json!({"stream": "cam-a", "start": start, "end": end, "tracks": ["v1"], "share": 1.0});
    assert_eq!(whole["cameras"][0], view);
    let complete = |doubts: Value| make_visit(json!({"doubts": doubts}))["complete"].clone();
    let sure = [json!([]), json!(["one_camera"]), json!(["one_camera", "stitched", "merged"])].map(complete);
    assert_eq!(sure, [true, true, true]);
    assert_eq!([json!(["gap"]), json!(["one_camera", "gap"])].map(complete), [false, false]);
    let open = make_visit(json!({"end": null, "cameras": [], "type": null}));
    assert_eq!((&open["state"], &open["label"], &open["duration_s"]), (&json!("open"), &json!("Vehicle"), &json!(0.0)));
    assert_eq!(open["doubts"], json!([{"code": "still_here", "text": "it has not left yet"}]));
    let odd = make_visit(json!({"start": "soon", "doubts": ["gap", "odd", {"code": "x"}, null], "type": "odd"}));
    assert_eq!((&odd["duration_s"], &odd["complete"]), (&Value::Null, &json!(false)));
    assert_eq!(odd["doubts"][1], json!({"code": "odd", "text": "odd"}));
    assert_eq!((odd["doubts"][2].clone(), odd["doubts"].as_array().unwrap().len()), (json!({"code": "x"}), 3));
    let noted = make_visit(json!({"doubts": ["one_camera"], "cameras": [{"stream": "cam-b"}, "cam-a"]}));
    assert_eq!(
        (&noted["complete"], &noted["label"], &noted["type_sure"]),
        (&json!(true), &json!("Semi-trailer"), &json!(0.95))
    );
    assert_eq!(noted["cameras"][0], json!({"stream": "cam-b"}));
    assert_eq!(noted["cameras"][1]["end"], "2026-12-03T05:34:02.000Z");
    let so_far = Visit::from_value(&make_visit(json!({"end": null, "duration_s": 60}))).unwrap();
    assert_eq!(so_far.cameras[0].end.unwrap().to_string(), "2026-12-03T05:32:20.000Z");
    assert_eq!(make_visit(json!("no object"))["id"], "weighbridge-V000001");
    let event = make_event("stopped", json!({"visit": null}));
    assert_eq!(event["id"], "weighbridge-stopped-2026-12-03T05:32:00.000Z");
    assert_eq!(make_event("left", json!({"visit": null, "place": null, "time": null}))["id"], "-left-");
    assert_eq!(make_event("stream_up", json!({"id": "e", "zone": "scale"}))["zone"], "scale");
    assert_eq!(make_event("stream_up", json!({}))["text"], "stream up");
}

#[tokio::test]
async fn the_fake_with_a_client() {
    let fake = FakeUnit::builder().chunk(3).build();
    fake.close_visit(make_visit(json!({})));
    fake.disconnect("listVisits", 1);
    let unit = client_of(&fake);
    let visits = unit.visits(()).all().await.unwrap();
    assert_eq!(visits[0].id, "weighbridge-V000001");
    fake.reply("getRoot", reply(200, Body::of_bytes(r#"{"api": "other"}"#)));
    assert_eq!(unit.api.get_root().await.unwrap().api.as_deref(), Some("other"));
    fake.fail("getHealth", Failure::new().status(429).code("too_many_requests").message("busy").retry_ms(1).times(2));
    assert_eq!(unit.api.get_health().await.unwrap().status.as_deref(), Some("ok"));
    assert_eq!(fake.slept().len(), 3);
    fake.fail("getHealth", Failure::new().retry_ms(40_000));
    let refused = error(unit.api.get_health().await);
    assert_eq!((refused.message.as_str(), refused.retry_ms), ("the unit is starting", Some(40_000)));
    assert_eq!(get(&fake, "/live").await.headers.get("content-type"), Some("text/event-stream"));
    fake.fail("live", Failure::new().retry_ms(1200));
    assert_eq!(get(&fake, "/live").await.headers.get("Retry-After"), Some("2"));
    assert_eq!(fake.open_streams(), 0);
    // an empty piece is never sent
    let whole = FakeUnit::builder().chunk(0).build();
    assert_eq!(kinds(&whole, "/live").await, ["hello"]);
}
