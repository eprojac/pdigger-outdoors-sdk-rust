//! The rules of live data one by one (SDK-DESIGN.md, 4): where a stream goes on, what counts as new, when it gives up.

use log::Level;
use pdigger_outdoors_sdk::api::Live;
use pdigger_outdoors_sdk::testing::{FakeUnit, make_event, make_visit, read_all};
use pdigger_outdoors_sdk::transport::{Body, Response};
use pdigger_outdoors_sdk::{
    AsyncStream, ClientOptions, ErrorCode, ExportQuery, FollowQuery, FramesQuery, LiveQuery, Message, OutdoorsClient,
    PacketsQuery, VisitsQuery, Yard,
};
use serde_json::{Map, Value, json};

use crate::client::Answers;
use crate::flows::{Script, run};
use crate::support::{Logged, client_of, error, frames, headers, yard_builder, yard_of, yard_unit};

const T0: &str = "2026-12-03T05:00:00.000Z";

// ---- a script of a unit ---------------------------------------------------------------------------------------------
fn sse(event: &str, data: &Value, id: &str) -> String {
    let id = if id.is_empty() { String::new() } else { format!("id: {id}\n") };
    format!("{id}event: {event}\ndata: {data}\n\n")
}

fn hello_at(id: impl Into<Value>, time: impl Into<Value>, boot: &str) -> String {
    let (id, time): (Value, Value) = (id.into(), time.into());
    sse("hello", &json!({"boot": boot, "id": id, "time": time}), "")
}

fn hello(id: impl Into<Value>) -> String {
    hello_at(id, T0, "b1")
}

/// A visit closes.
fn closed(id: i64, visit: &str) -> String {
    closed_with(id, visit, json!({}))
}

fn closed_with(id: i64, visit: &str, more: Value) -> String {
    let visit = made(visit, more);
    sse("visit", &json!({"change": "closed", "visit": visit}), &id.to_string())
}

fn made(visit: &str, mut more: Value) -> Value {
    more["id"] = visit.into();
    make_visit(more)
}

/// The live stream is asked for with these parameters, and gives these pieces.
fn live<const N: usize>(query: Value, last: Option<i64>, chunks: [String; N], end: &str) -> Value {
    let mut request = json!({"path": "/api/v3/live", "query": query});
    if let Some(last) = last {
        request["last_event_id"] = last.to_string().into();
    }
    json!({"request": request, "reply": {"chunks": chunks.to_vec(), "end": end}})
}

/// The same for visits, as `follow` asks for them.
fn visits<const N: usize>(last: Option<i64>, chunks: [String; N], end: &str) -> Value {
    live(json!({"kinds": "visit"}), last, chunks, end)
}

/// This is asked for, and this is the reply.
fn get(path: &str, query: Value, status: u16, reply: Value) -> Value {
    json!({"request": {"path": format!("/api/v3{path}"), "query": query}, "reply": {"status": status, "json": reply}})
}

/// The closed visits since then are asked for; the page is of the time from `start` on.
fn history(since: &str, start: Option<&str>, visits: &[Value]) -> Value {
    let query = json!({"kind": "vehicle", "state": "closed", "from": since, "order": "asc", "limit": "200"});
    get("/visits", query, 200, json!({"items": visits, "next": null, "from": start, "to": T0}))
}

/// What zones are called is asked for.
fn names() -> [Value; 2] {
    let places = json!({"items": [{"id": "weighbridge", "zones": [{"id": "scale", "name": "Scale"}]}]});
    let streams = json!({"items": [{"id": "cam-a", "place": "weighbridge"}]});
    [get("/places", json!({}), 200, places), get("/streams", json!({}), 200, streams)]
}

/// What the script gives; it must be asked exactly what it says, in both modes.
async fn play(call: &str, args: Value, exchanges: &[&[Value]]) -> Vec<String> {
    let exchanges = exchanges.concat();
    let wanted = exchanges.len();
    let vector = json!({"call": call, "args": args, "client": {}, "exchanges": exchanges});
    let got = run(&vector, false).await;
    assert_eq!((&got["wrong"], &got["end"], &got["requests"]), (&json!([]), &json!("script"), &json!(wanted)), "{got}");
    if call == "follow" {
        assert_eq!(run(&vector, true).await, got);
    }
    let name = |item: &Value| {
        let first = item.as_str().unwrap().split(',').next().unwrap_or_default().to_owned();
        first.rsplit(' ').next().unwrap_or_default().to_owned()
    };
    got["items"].as_array().unwrap().iter().map(name).collect()
}

async fn follow(args: Value, exchanges: &[&[Value]]) -> Vec<String> {
    play("follow", args, exchanges).await
}

// ---- pages ----------------------------------------------------------------------------------------------------------
#[tokio::test]
async fn so_many_of_several_pages() {
    let fake = FakeUnit::new();
    for n in 0..450 {
        let start = format!("2026-12-03T05:{:02}:{:02}.000Z", n / 60, n % 60);
        fake.add_visit(make_visit(json!({"id": format!("v{n:04}"), "start": start})));
    }
    let mut before = 0;
    for wanted in [1, 199, 200, 201, 250, 399, 400, 401, 450] {
        let found = yard_of(&fake).visits(VisitsQuery::new().limit(wanted)).await.unwrap();
        let ids: Vec<String> = found.iter().map(|v| v.id().to_owned()).collect();
        assert_eq!(ids, (450 - wanted..450).map(|n| format!("v{n:04}")).collect::<Vec<_>>());
        let requests = fake.requests();
        let asked = requests[before..].iter().filter(|r| r.operation == "listVisits");
        let asked: Vec<usize> = asked.map(|r| r.params["limit"].parse().unwrap()).collect();
        before = requests.len();
        assert_eq!(asked, (0..wanted.div_ceil(200)).map(|k| (wanted - 200 * k).min(200)).collect::<Vec<_>>());
    }
}

// ---- connecting again -----------------------------------------------------------------------------------------------
/// `bye` is the end, also when the connection stays open; what came in the same piece is still given.
#[tokio::test]
async fn what_comes_after_bye_waits_for_the_next_connection() {
    let bye = sse("bye", &json!({"reason": "max_s"}), "");
    let together = format!("{}{bye}{}", closed(2, "v2"), closed(3, "v3"));
    let items = follow(
        json!({"kind": "all"}),
        &[
            &[visits(None, [hello(1), together, closed(4, "v4")], "close")],
            &names(),
            &[visits(Some(3), [hello(4), closed(4, "v4")], "break"), visits(Some(4), [hello(4)], "close")],
        ],
    )
    .await;
    assert_eq!(items, ["v2", "v3", "v4"]);
}

async fn first_error<T: Send + 'static>(stream: AsyncStream<T>) -> (ErrorCode, Option<u16>, Option<String>) {
    let error = error(stream.take_vec(1).await);
    (error.code, error.status, error.field)
}

#[tokio::test]
async fn a_reply_that_refuses_a_stream_is_read() {
    let yard = yard_of(&yard_unit());
    let wrong = |field: &str| (ErrorCode::InvalidParam, Some(400), Some(field.to_owned()));
    assert_eq!(first_error(yard.place("nowhere").follow(())).await, wrong("place"));
    assert_eq!(first_error(yard.place("nowhere").follow(FollowQuery::new().since("-1h"))).await, wrong("place"));
    assert_eq!(first_error(yard.follow(FollowQuery::new().since("soon"))).await, wrong("from"));
    let unit = client_of(&yard_unit());
    assert_eq!(first_error(unit.live(LiveQuery::new().place("nowhere"))).await, wrong("place"));
    assert_eq!(first_error(unit.follow(FollowQuery::new().place("nowhere"))).await, wrong("place"));
    assert_eq!(first_error(unit.export(ExportQuery::new().place("nowhere"))).await, wrong("place"));
}

#[tokio::test]
async fn giving_up_is_for_every_stream() {
    async fn all<T: Send + 'static>(stream: AsyncStream<T>) -> String {
        error(stream.all().await).message
    }
    let fake = yard_builder().frames("cam-a", &frames()).stored_frames(20).build();
    fake.bye_after("live", 1, 99, "restart");
    fake.bye_after("streamFrames", 1, 99, "restart");
    let unit = client_of(&fake);
    let words = "gave up after 2 reconnects: the unit ends every connection at once";
    assert_eq!(all(unit.live(LiveQuery::new().max_reconnects(2))).await, words);
    assert_eq!(all(unit.follow(FollowQuery::new().max_reconnects(2))).await, words);
    assert_eq!(all(unit.follow(FollowQuery::new().since("now").max_reconnects(2))).await, words);
    assert_eq!(all(unit.streams.frames("cam-a", FramesQuery::new().max_reconnects(2))).await, words);
    assert_eq!(all(unit.streams.packets("cam-a", PacketsQuery::new().max_reconnects(2))).await, words);
}

#[tokio::test]
async fn one_connection_only() {
    let fake = yard_builder().frames("cam-a", &frames()).stored_frames(20).build();
    let unit = client_of(&fake);
    fake.bye_after("live", 2, 1, "restart");
    let messages = unit.api.live(Live::new().kinds("visit").last_event_id(50)).all().await.unwrap();
    assert_eq!(messages.iter().map(Message::kind).collect::<Vec<_>>(), ["hello", "visit", "bye"]);
    fake.bye_after("streamFrames", 2, 3, "restart");
    assert_eq!(unit.api.stream_frames("cam-a", ()).all().await.unwrap().len(), 1);
    assert_eq!(unit.streams.frames("cam-a", FramesQuery::new().resume(false)).all().await.unwrap().len(), 1);
    assert_eq!(unit.streams.packets("cam-a", PacketsQuery::new().resume(false)).all().await.unwrap().len(), 1);
    fake.break_after("live", 1, 1);
    assert_eq!(error(unit.api.live(()).all().await).code, ErrorCode::Transport);
    let seen = |operation| fake.requests().iter().filter(|r| r.operation == operation).count();
    assert_eq!((seen("live"), seen("streamFrames")), (2, 3));
}

#[tokio::test]
async fn what_is_logged_of_a_break() {
    let logged = Logged::new();
    let fake = FakeUnit::new();
    fake.break_after("live", 1, 1);
    fake.bye_after("live", 1, 1, "restart");
    fake.inject("live", 1, "event: visit\nid: 5\ndata: {}\n\n");
    assert!(read_all(yard_of(&fake).follow(())).await.unwrap().is_empty());
    let said = logged.lines(Level::Warn);
    assert_eq!(said.len(), 2, "{said:?}");
    assert_eq!(said[0], "a 'visit' message was skipped: decode: message: no 'visit'");
    assert!(
        said[1].starts_with("the stream broke (transport: the connection broke); connecting again in 0."),
        "{said:?}"
    );
}

// ---- messages -------------------------------------------------------------------------------------------------------
/// The messages of one connection that gives this text.
async fn messages_of(text: String) -> Vec<Message> {
    let answer = move |_: &_| Ok(Response::new(200, headers([]), Body::of_bytes(text.clone())));
    let options = ClientOptions::new().url("http://x").transport(Answers(answer));
    OutdoorsClient::new(options).unwrap().api.live(()).all().await.unwrap()
}

#[tokio::test]
async fn numbers_of_messages() {
    for (kind, number, id) in [
        ("event", "7", Some(7)),
        ("event", "999999999999999999", Some(999_999_999_999_999_999)),
        ("event", "1000000000000000000", None),
        ("event", "\u{667}", None),
        ("event", "\u{b2}", None),
        ("event", "-7", None),
        ("event", "7.0", None),
        ("now", "7", None),
        ("odd", "7", None),
        ("hello", "7", None),
    ] {
        let mut data = make_event("stopped", json!({"place": "weighbridge"}));
        (data["boot"], data["id"]) = ("b".into(), 1.into());
        let messages = messages_of(sse(kind, &data, number)).await;
        assert_eq!(messages.iter().map(|m| (m.kind(), m.id())).collect::<Vec<_>>(), [(kind, id)], "{number}");
    }
}

#[tokio::test]
async fn a_number_that_does_not_count_is_no_place_to_go_on() {
    let event = make_event("stopped", json!({"time": T0}));
    let now = sse("now", &json!({"place": "p"}), "90");
    let items = play(
        "live",
        json!({}),
        &[
            &names(),
            &[
                live(
                    json!({}),
                    None,
                    [hello(3), sse("event", &event, "4"), now, sse("event", &json!({}), "91")],
                    "break",
                ),
                live(json!({}), Some(4), [hello(4), sse("event", &event, "5")], "close"),
            ],
        ],
    )
    .await;
    assert_eq!(items.len(), 3);
}

/// The same number is not another log: versions that were given are still known.
#[tokio::test]
async fn a_visit_that_the_log_tells_again() {
    let version = |id, rev: i64| closed_with(id, "v1", json!({"rev": rev}));
    let items = play(
        "live",
        json!({}),
        &[
            &names(),
            &[
                live(json!({}), None, [hello(3), version(4, 2)], "break"),
                live(json!({}), Some(4), [hello(4), version(5, 2), version(6, 1), version(7, 3)], "break"),
                live(json!({}), Some(7), [hello(7)], "close"),
            ],
        ],
    )
    .await;
    assert_eq!(items, ["v1", "v1"]);
}

#[tokio::test]
async fn a_log_that_starts_over() {
    let items = play(
        "live",
        json!({}),
        &[
            &names(),
            &[
                live(json!({}), None, [hello(3), closed(4, "v1")], "break"),
                live(json!({}), Some(4), [hello(0), closed(1, "v1")], "break"),
                live(json!({}), Some(1), [hello(1)], "close"),
            ],
        ],
    )
    .await;
    assert_eq!(items, ["v1", "v1"]);
}

/// Also when it is above the newest message given: its visits come again, the stream goes on from the newest message
/// given, and the next hello forgets nothing again.
#[tokio::test]
async fn a_log_that_starts_over_below_the_highest_number_told() {
    let items = play(
        "live",
        json!({}),
        &[
            &names(),
            &[
                live(json!({}), None, [hello(3), closed(4, "v1")], "break"),
                live(json!({}), Some(4), [hello(20)], "break"),
                live(json!({}), Some(4), [hello(19), closed(20, "v1")], "break"),
                live(json!({}), Some(20), [hello(20), closed(21, "v1")], "break"),
                live(json!({}), Some(21), [hello(21)], "close"),
            ],
        ],
    )
    .await;
    assert_eq!(items, ["v1", "v1"]);
}

#[tokio::test]
async fn a_replay_keeps_its_scope_across_reconnects_even_before_the_first_message() {
    let scoped = |token: Value| sse("hello", &json!({"id": 8, "replay_scope": token}), "");
    let original = json!({"since": T0});
    let first = json!({"replay_scope": "a+/ b=%"});
    let next = json!({"replay_scope": "next"});
    let items = play(
        "live",
        original.clone(),
        &[
            &names(),
            &[
                live(original.clone(), None, [scoped(json!("a+/ b=%"))], "break"),
                live(first, None, [scoped(json!("next")), closed(3, "va")], "break"),
                live(next, Some(3), [scoped(json!("")), closed(4, "vb")], "break"),
                live(json!({}), Some(4), [scoped(json!(5)), closed(5, "vc")], "break"),
                live(json!({}), Some(5), [scoped(json!("more"))], "break"),
                live(json!({"replay_scope": "more"}), Some(5), [hello(8)], "break"),
                live(json!({}), Some(5), [closed(6, "vd")], "close"),
            ],
        ],
    )
    .await;
    assert_eq!(items, ["va", "vb", "vc", "vd"]);
}

#[tokio::test]
async fn a_hello_without_a_number() {
    let none = || hello(Value::Null);
    let items = play(
        "live",
        json!({}),
        &[
            &names(),
            &[
                live(json!({}), None, [none()], "break"),
                live(json!({}), None, [none(), closed(4, "v1")], "break"),
                live(json!({}), Some(4), [none(), closed(4, "v1"), closed(5, "v1")], "break"),
                live(json!({}), Some(5), [hello(5)], "close"),
            ],
        ],
    )
    .await;
    assert_eq!(items, ["v1"]);
}

// ---- follow ---------------------------------------------------------------------------------------------------------
#[tokio::test]
async fn a_follower_is_not_confused_by_a_hello_without_a_number() {
    let old = |id| closed_with(id, "v1", json!({"rev": null}));
    let items = follow(
        json!({}),
        &[
            &[visits(None, [hello(7), old(8)], "break")],
            &names(),
            &[
                visits(Some(8), [hello(Value::Null), old(9)], "break"),
                visits(Some(9), [hello(9), old(10)], "break"),
                visits(Some(10), [hello(10)], "close"),
            ],
        ],
    )
    .await;
    assert_eq!(items, ["v1"]);
}

/// Below the highest number seen, be it a message's or only a hello's.
#[tokio::test]
async fn a_follower_forgets_when_the_log_starts_over() {
    let items = follow(
        json!({}),
        &[
            &[visits(None, [hello(7), closed(8, "v1")], "break")],
            &names(),
            &[
                visits(Some(8), [hello(20)], "break"),
                visits(Some(8), [hello(19), closed(20, "v1")], "break"),
                visits(Some(20), [hello(20)], "close"),
            ],
        ],
    )
    .await;
    assert_eq!(items, ["v1", "v1"]);
    // a visit without versions shows that it forgot
    for (newest, wanted) in [(19, &["v1", "v1"][..]), (20, &["v1"])] {
        let old = |id| closed_with(id, "v1", json!({"rev": null}));
        let items = follow(
            json!({}),
            &[
                &[visits(None, [hello(7), old(8)], "break")],
                &names(),
                &[
                    visits(Some(8), [hello(20)], "break"),
                    visits(Some(8), [hello(newest), old(20)], "break"),
                    visits(Some(20), [hello(20)], "close"),
                ],
            ],
        )
        .await;
        assert_eq!(items, wanted, "{newest}");
    }
    let items = follow(
        json!({}),
        &[
            &[visits(None, [hello(7), closed(8, "v1")], "break")],
            &names(),
            &[visits(Some(8), [hello_at(7, T0, "b2"), closed(8, "v1")], "break")],
            &names(),
            &[visits(Some(8), [hello_at(8, T0, "b2")], "close")],
        ],
    )
    .await;
    assert_eq!(items, ["v1", "v1"]);
}

/// An older message told again does not lower the number that a falling hello is held against.
#[tokio::test]
async fn a_follower_keeps_the_highest_number_seen() {
    for rev in [json!({}), json!({"rev": null})] {
        let visit = |id, name| closed_with(id, name, rev.clone());
        let items = follow(
            json!({}),
            &[
                &[visits(None, [hello(7), visit(8, "v1")], "break")],
                &names(),
                &[
                    visits(Some(8), [hello(20), visit(15, "v2")], "break"),
                    visits(Some(15), [hello(19), visit(20, "v1")], "break"),
                    visits(Some(20), [hello(20)], "close"),
                ],
            ],
        )
        .await;
        assert_eq!(items, ["v1", "v2", "v1"], "{rev}");
    }
}

#[tokio::test]
async fn names_that_could_not_be_read_are_read_at_the_next_connection() {
    let zones = json!({"zones": [{"zone": "scale", "start": T0, "end": T0, "duration_s": 5}]});
    let there = |id, visit| closed_with(id, visit, zones.clone());
    let second = |id| hello_at(id, T0, "b2");
    let no_names = get("/places", json!({}), 404, json!({"error": {"code": "no_data"}}));
    let exchanges: &[&[Value]] = &[
        &[visits(None, [hello(1), there(2, "v2")], "break")],
        &names(),
        &[visits(Some(2), [second(2), there(3, "v3")], "break"), no_names],
        &[visits(Some(3), [second(3), there(4, "v4")], "break")],
        &names(),
        &[visits(Some(4), [second(4), there(5, "v5")], "break"), visits(Some(5), [second(5)], "close")],
    ];
    assert_eq!(follow(json!({}), exchanges).await, ["v2", "v3", "v4", "v5"]);
    let script = Script::new(&exchanges.concat().into());
    let options = ClientOptions::new().url("http://x").transport(script);
    let yard = Yard::new(options.sleep(|_| std::future::ready(()))).unwrap();
    let reports = yard.follow(()).take_vec(4).await.unwrap();
    let zone = |text: String| text.lines().nth(1).unwrap().split_whitespace().nth(1).unwrap().to_owned();
    assert_eq!(reports.iter().map(|r| zone(r.describe())).collect::<Vec<_>>(), ["Scale", "scale", "Scale", "Scale"]);
}

/// The history is read from the first hello's time, less the minute in which a visit closes.
#[tokio::test]
async fn a_gap_before_any_visit() {
    let gap = sse("gap", &json!({"missed": 3}), "");
    let items = follow(
        json!({}),
        &[
            &[visits(None, [hello(1)], "break")],
            &names(),
            &[
                visits(Some(1), [hello_at(9, "2026-12-03T06:00:00.000Z", "b1"), gap], "close"),
                history("2026-12-03T04:59:00.000Z", None, &[made("v1", json!({}))]),
                visits(Some(1), [hello(9)], "close"),
            ],
        ],
    )
    .await;
    assert_eq!(items, ["v1"]);
}

/// The time is that of the hello of the live stream, not of the one that only told the number.
#[tokio::test]
async fn a_gap_before_any_visit_with_since() {
    let gap = || sse("gap", &json!({}), "");
    let start = Some("2026-12-03T05:10:00.000Z");
    let items = follow(
        json!({"since": "2026-12-03"}),
        &[
            &[visits(None, [hello(1)], "close")],
            &names(),
            &[
                history("2026-12-03", Some("2026-12-03T01:00:00.000Z"), &[]),
                visits(Some(1), [hello_at(1, "2026-12-03T05:20:00.000Z", "b1"), gap()], "break"),
                history("2026-12-03T05:10:00.000Z", start, &[]),
                visits(Some(1), [hello(1), gap()], "close"),
                history("2026-12-03T05:10:00.000Z", start, &[]),
                visits(Some(1), [hello(1)], "close"),
            ],
        ],
    )
    .await;
    assert!(items.is_empty());
}

/// The newest time any visit told of, not the last one: an open visit counts too.
#[tokio::test]
async fn a_gap_is_filled_from_ten_minutes_before_the_newest_time() {
    let open = json!({"start": "2026-12-03T07:00:00.000Z", "end": null, "duration_s": 600.0});
    let open = sse("visit", &json!({"change": "updated", "visit": made("v9", open)}), "2");
    let gap = sse("gap", &json!({}), "");
    let items = follow(
        json!({}),
        &[
            &[visits(None, [hello(1), open, closed(3, "v1"), gap], "close")],
            &names(),
            &[
                history("2026-12-03T07:00:00.000Z", None, &[made("v1", json!({})), made("v2", json!({}))]),
                visits(Some(3), [hello(3)], "close"),
            ],
        ],
    )
    .await;
    assert_eq!(items, ["v1", "v2"]);
}

#[tokio::test]
async fn a_gap_when_no_time_is_known() {
    let none = |id: i64| hello_at(id, Value::Null, "b1");
    let gap = || sse("gap", &json!({}), "");
    let items = follow(
        json!({}),
        &[
            &[visits(None, [none(1), gap()], "break")],
            &names(),
            &[
                visits(Some(1), [none(1), closed(2, "v1"), gap()], "break"),
                history("2026-12-03T05:24:02.000Z", None, &[made("v2", json!({}))]),
                visits(Some(2), [none(2)], "close"),
            ],
        ],
    )
    .await;
    assert_eq!(items, ["v1", "v2"]);
}

#[tokio::test]
async fn stored_visits_come_in_the_order_they_ended() {
    let stay = |id, start: &str, end: Value| {
        made(id, json!({"start": format!("2026-12-03T05:{start}:00Z"), "end": end, "state": "closed"}))
    };
    let a = stay("a", "00", json!("2026-12-03T05:50:00Z"));
    let b = stay("b", "10", json!("2026-12-03T05:20:00Z"));
    let c = stay("c", "30", Value::Null);
    let d = stay("d", "15", json!("2026-12-03T05:20:00Z"));
    let items = follow(
        json!({"since": "-2h"}),
        &[
            &[visits(None, [hello(1)], "close")],
            &names(),
            &[history("-2h", Some(T0), &[a, d, b, c]), visits(Some(1), [hello(1)], "close")],
        ],
    )
    .await;
    assert_eq!(items, ["b", "d", "c", "a"]);
}

/// The connection that tells the number is closed again: nothing more is read of it.
#[tokio::test]
async fn only_the_first_message_tells_where_the_log_is() {
    let items = follow(
        json!({"since": "-2h"}),
        &[
            &[visits(None, [hello(1) + &closed(2, "v2"), closed(3, "v3")], "close")],
            &names(),
            &[
                history("-2h", Some(T0), &[]),
                visits(Some(1), [hello(3), closed(2, "v2"), closed(3, "v3")], "close"),
                visits(Some(3), [hello(3)], "close"),
            ],
        ],
    )
    .await;
    assert_eq!(items, ["v2", "v3"]);
}

// ---- frames ---------------------------------------------------------------------------------------------------------
fn frame(g: usize, ms: i64) -> Value {
    let time = format!("2026-12-03T05:{:02}:{:02}.{:03}Z", ms / 60_000, ms / 1000 % 60, ms % 1000);
    json!({"stream": "cam-a", "g": g, "time": time})
}

/// The numbers of the frames that are given, of frames with these times.
async fn frames_of(times: &[i64], mut args: Map<String, Value>) -> Vec<usize> {
    let mut chunks = vec![sse("stream", &json!({"id": "cam-a"}), "")];
    chunks.extend(times.iter().enumerate().map(|(g, ms)| sse("frame", &frame(g, *ms), "")));
    let request = json!({"path": "/api/v3/streams/cam-a/live", "query": {}});
    args.insert("stream".to_owned(), "cam-a".into());
    let exchanges = [json!({"request": request, "reply": {"chunks": chunks}})];
    let got = run(&json!({"call": "frames", "args": args, "exchanges": exchanges}), false).await;
    assert_eq!(got["wrong"], json!([]));
    let number = |item: &Value| item.as_str().unwrap().split(' ').nth(1).unwrap().parse().unwrap();
    got["items"].as_array().unwrap().iter().map(number).collect()
}

fn every(seconds: impl Into<Value>) -> Map<String, Value> {
    [("every".to_owned(), seconds.into())].into_iter().collect()
}

#[tokio::test]
async fn frames_at_most_so_often() {
    assert_eq!(frames_of(&[0, 398, 399], every(0.4)).await, [0, 2]);
    assert_eq!(frames_of(&[0, 399, 798], every(0.4)).await, [0, 1, 2]);
    assert_eq!(frames_of(&[0, 399, 797], every(0.4)).await, [0, 1]);
    assert_eq!(frames_of(&[0, 400, 400, 399, 800], every(0.4)).await, [0, 1, 4]);
    assert_eq!(frames_of(&[0, 999, 1998, 2996, 2997], every(1)).await, [0, 1, 2, 4]);
    assert_eq!(frames_of(&[0, 1, 2], every(0.0)).await, [0, 1, 2]);
}

#[tokio::test]
async fn a_camera_whose_clock_was_set_back() {
    // 60 s is late, not another timeline
    assert_eq!(frames_of(&[120_000, 60_000, 60_001, 120_001], Map::new()).await, [0, 3]);
    assert_eq!(frames_of(&[120_000, 59_999, 60_000, 59_998], Map::new()).await, [0, 1, 2]);
    assert_eq!(frames_of(&[120_000, 59_999, 60_000], every(30.0)).await, [0, 1]);
}

#[tokio::test]
async fn frames_after_a_break_are_read_from_the_newest_one_on() {
    let fake = yard_builder().frames("cam-a", &frames()).stored_frames(8).build();
    fake.break_after("streamFrames", 3, 1);
    let got = client_of(&fake).streams.frames("cam-a", ()).take_vec(17).await.unwrap();
    assert_eq!(got.iter().map(|f| f.g).collect::<Vec<_>>(), (26349..26366).collect::<Vec<_>>());
    let requests = fake.requests();
    let asked = requests.iter().filter(|r| r.operation == "listStreamFrames");
    assert_eq!(asked.map(|r| r.params["from"].as_str()).collect::<Vec<_>>(), ["2026-12-03T06:57:01.840Z"]);
}

#[tokio::test]
async fn an_event_that_is_no_frame_is_passed_over_in_silence() {
    let logged = Logged::new();
    let fake = yard_builder().frames("cam-a", &frames()).stored_frames(20).build();
    fake.inject("streamFrames", 0, "event: odd\ndata: {}\n\n");
    fake.bye_after("streamFrames", 2, 1, "restart");
    assert_eq!(client_of(&fake).api.stream_frames("cam-a", ()).all().await.unwrap().len(), 1);
    assert_eq!([Level::Warn, Level::Debug].map(|level| logged.lines(level).len()), [0, 0]);
}
