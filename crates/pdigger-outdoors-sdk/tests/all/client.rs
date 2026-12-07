//! Advanced mode on a fake unit.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

use futures::StreamExt;
use futures::future::BoxFuture;
use futures::stream;
use pdigger_outdoors_sdk::api::{
    ExportLog, GetCounts, GetFrame, GetNow, GetVisitPath, ListEvents, ListStreamFrames, ListStreams, ListVisits, Live,
    StreamFrames,
};
use pdigger_outdoors_sdk::testing::{Failure, FakeUnit, is_exhausted, make_event, make_visit, read_all, use_fake};
use pdigger_outdoors_sdk::transport::{Body, Headers, Request, Response, Transport};
use pdigger_outdoors_sdk::{
    AsyncStream, ClientOptions, ErrorCode, EventPages, ExportQuery, FollowQuery, FrameHistory, FramesQuery, LiveQuery,
    Message, OutdoorsClient, OutdoorsError, PacketsQuery, RecordQuery, Result, VisitPages, WaitQuery, WatchQuery, What,
};
use serde_json::{Value, json};

use crate::package::operations;
use crate::support::{
    VISIT, client_of, error, frames, headers, invalid, refused, yard_builder, yard_of, yard_recording, yard_unit,
};

/// All a stream of a fake unit gives until the fake has nothing left.
pub async fn everything<T: Send + 'static>(mut stream: AsyncStream<T>) -> Vec<T> {
    let mut items = Vec::new();
    loop {
        match stream.next().await.expect("the stream ended") {
            Ok(item) => items.push(item),
            Err(error) if is_exhausted(&error) => return items,
            Err(error) => panic!("{error}"),
        }
    }
}

fn kinds(messages: &[Message]) -> BTreeSet<&str> {
    messages.iter().map(Message::kind).collect()
}

fn ids(messages: &[Message]) -> Vec<i64> {
    messages.iter().filter_map(Message::id).collect()
}

/// A unit that answers every request in the same way.
#[derive(Clone)]
pub struct Answers<F>(pub F);

impl<F: Fn(&Request) -> Result<Response> + Clone + Send + Sync + 'static> Transport for Answers<F> {
    fn send(&self, request: Request) -> BoxFuture<'static, Result<Response>> {
        let reply = (self.0)(&request);
        Box::pin(async move { reply })
    }
}

fn client_with(transport: impl Transport) -> OutdoorsClient {
    OutdoorsClient::new(ClientOptions::new().url("http://unit").transport(transport).retries(0)).unwrap()
}

pub fn reply(status: u16, body: Body) -> Response {
    Response::new(status, Headers::default(), body)
}

// ---- the API --------------------------------------------------------------------------------------------------------
#[tokio::test]
async fn every_operation_of_the_unit_and_its_streams() {
    let fake = yard_builder().frames("cam-a", &frames()).stored_frames(20).build();
    let api = client_of(&fake).api;
    assert_eq!(api.get_root().await.unwrap().boot, Some(fake.boot()));
    assert_eq!(api.get_open_api().await.unwrap()["paths"].as_object().unwrap().len(), 22);
    assert_eq!(api.get_health().await.unwrap().status.as_deref(), Some("ok"));
    let metrics = api.get_metrics().await.unwrap();
    assert_eq!((metrics.items[0].name.as_str(), metrics.items[0].value), ("outdoors_visits", 19.0));
    assert!(metrics.text.starts_with("# TYPE outdoors_visits gauge\n"));
    assert_eq!(metrics.items[1].labels["stream"], "cam-a");
    let cameras = ListStreams::new().place("weighbridge").kind("camera");
    assert_eq!(api.list_streams(cameras).await.unwrap().len(), 3);
    assert_eq!(api.get_stream("cam-a").await.unwrap().name.as_deref(), Some("Gatehouse"));
    let ask = ListStreamFrames::new().from_("2026-12-03T06:57:00Z").to("now").every(0.5);
    let page = api.list_stream_frames("cam-a", ask.clone().limit(5)).await.unwrap();
    assert_eq!(page.items.iter().map(|f| f.g).collect::<Vec<_>>(), [26341, 26344, 26347, 26350, 26353]);
    let page = api.list_stream_frames("cam-a", ask.cursor(page.next.unwrap())).await.unwrap();
    assert_eq!(page.items.iter().map(|f| f.g).collect::<Vec<_>>(), [26356, 26359]);
    assert_eq!(page.next, None);
    assert_eq!(api.get_frame("cam-a", ()).await.unwrap().g, 26360);
    assert_eq!(api.get_frame("cam-a", 26355).await.unwrap().packet(), None);
    let raw = GetFrame::new().g(26350).layers(["clean", "raw"]);
    assert!(api.get_frame("cam-a", raw).await.unwrap().packet().is_some());
    let live = api.stream_frames("cam-a", StreamFrames::new().layers("clean").max_s(60));
    assert_eq!(live.take_vec(2).await.unwrap().iter().map(|f| f.g).collect::<Vec<_>>(), [26361, 26362]);
    assert!(api.get_stream_picture("cam-a", "now").await.unwrap().time.is_some());
    assert_eq!(api.list_places().await.unwrap().len(), 3);
    assert_eq!(api.get_place("weighbridge").await.unwrap().units.as_deref(), Some("m"));
    let then = GetNow::new().at("2026-12-03T05:33:00Z").kind("vehicle");
    assert_eq!(api.get_now("weighbridge", then).await.unwrap().vehicles, 1);
    assert_eq!(api.get_alignment("weighbridge").await.unwrap().reference.as_deref(), Some("cam-a"));
    assert_eq!(format!("{api:?}"), "Api(http://fake)");
    assert_eq!(fake.requests().len(), 17);
}

#[tokio::test]
async fn every_operation_of_the_history_and_live() {
    let fake = yard_unit();
    let api = client_of(&fake).api;
    let visits = ListVisits::new().place("weighbridge").stream("cam-a").kind("vehicle").type_("semi_trailer");
    let visits = visits.load("loaded").state("closed").zone("scale").complete(true).min_s(1.0);
    let visits = visits.from_("2026-12-03").to("2026-12-03").order("desc").limit(1);
    let page = api.list_visits(visits.clone()).await.unwrap();
    assert_eq!((page.items[0].id.as_str(), page.next.is_some()), ("weighbridge-V000018", true));
    assert_eq!(page.to_value()["items"].as_array().unwrap().len(), 1);
    let page = api.list_visits(visits.cursor(page.next.unwrap())).await.unwrap();
    assert_eq!(page.items[0].id, VISIT);
    assert_eq!(api.get_visit(VISIT).await.unwrap().id, VISIT);
    assert_eq!(api.get_visit_path(VISIT, 1.0).await.unwrap().points.len(), 2);
    assert!(!api.get_visit_picture(VISIT, "best").await.unwrap().jpeg.is_empty());
    let events = ListEvents::new().place("weighbridge").stream("cam-b").visit(VISIT).kind("left");
    let events = events.from_("2026-12-03").to("now").order("asc").limit(9);
    let found = api.list_events(events).await.unwrap().items;
    assert_eq!(found.iter().map(|e| e.id.clone().unwrap()).collect::<Vec<_>>(), [format!("{VISIT}-e11")]);
    let days = GetCounts::new().place("weighbridge").kind("vehicle").from_("-3d").to("now").bucket("day");
    assert!(!api.get_counts(days).await.unwrap().buckets.is_empty());
    let long = api.get_counts(GetCounts::new().zone("scale").min_s(100.0)).await.unwrap().total.arrived;
    let all_on_it = api.get_counts(GetCounts::new().zone("scale")).await.unwrap().total.arrived;
    let all = api.get_counts(()).await.unwrap().total.arrived;
    assert!(0 < long && long < all_on_it && all_on_it < all);
    let first = api.live(Live::new().place("weighbridge").kinds(["visit"]).since("-1h").max_s(60));
    assert_eq!(first.take_vec(1).await.unwrap()[0].kind(), "hello");
    let more = api.live(Live::new().stream("cam-a").kinds("visit").last_event_id(50)).take_vec(3).await.unwrap();
    assert_eq!(more.iter().map(Message::kind).collect::<Vec<_>>(), ["hello", "visit", "visit"]);
    assert!(ids(&more).into_iter().all(|id| id > 50));
    let lines = ExportLog::new().place("weighbridge").from_("2026-12-03").to("now").kinds("event");
    let lines = api.export_log(lines).take_vec(2).await.unwrap();
    assert!(lines[0].contains("\"om3-record-1\""));
    assert!(lines[1].contains("\"event\""));
}

#[tokio::test]
async fn all_operations_are_asked_for_by_their_names() {
    let fake = yard_builder().frames("cam-a", &frames()).stored_frames(20).build();
    let unit = client_of(&fake);
    let api = &unit.api;
    let asked: Vec<Result<()>> = vec![
        api.get_root().await.map(drop),
        api.get_open_api().await.map(drop),
        api.get_health().await.map(drop),
        api.get_metrics().await.map(drop),
        api.list_streams(()).await.map(drop),
        api.get_stream("cam-a").await.map(drop),
        api.list_stream_frames("cam-a", ()).await.map(drop),
        api.get_frame("cam-a", ()).await.map(drop),
        api.stream_frames("cam-a", ()).take_vec(1).await.map(drop),
        api.get_stream_picture("cam-a", ()).await.map(drop),
        api.list_places().await.map(drop),
        api.get_place("weighbridge").await.map(drop),
        api.get_now("weighbridge", ()).await.map(drop),
        api.get_alignment("weighbridge").await.map(drop),
        api.list_visits(()).await.map(drop),
        api.get_visit(VISIT).await.map(drop),
        api.get_visit_path(VISIT, ()).await.map(drop),
        api.get_visit_picture(VISIT, ()).await.map(drop),
        api.list_events(()).await.map(drop),
        api.get_counts(()).await.map(drop),
        api.live(()).take_vec(1).await.map(drop),
        api.export_log(()).take_vec(1).await.map(drop),
    ];
    assert!(asked.iter().all(Result::is_ok), "{asked:?}");
    let seen: Vec<String> = fake.requests().into_iter().map(|seen| seen.operation).collect();
    assert_eq!(seen, operations().into_iter().map(|(name, _)| name).collect::<Vec<_>>());
    assert!(fake.requests().iter().all(|seen| seen.params.is_empty()));
}

#[tokio::test]
async fn errors_of_operations() {
    let unit = client_of(&yard_unit());
    let none = error(unit.api.get_visit("nothing").await);
    assert_eq!((none.code, none.status), (ErrorCode::NotFound, Some(404)));
    assert_eq!(refused(unit.api.list_events(ListEvents::new().from_(f64::NAN)).await), invalid("from"));
    assert_eq!(refused(unit.api.get_counts(GetCounts::new().to(f64::NAN)).await), invalid("to"));
    assert_eq!(refused(unit.api.get_now("weighbridge", GetNow::new().at(1e12)).await), invalid("at"));
    assert_eq!(refused(unit.api.live(Live::new().since(f64::NAN)).take_vec(1).await), invalid("since"));
    assert_eq!(refused(unit.api.export_log(ExportLog::new().to(f64::NAN)).take_vec(1).await), invalid("to"));
    let path = unit.api.get_visit_path("a/b c?", GetVisitPath::new().step(2.5)).await;
    assert_eq!(error(path).message, "no visit 'a/b c?'");
}

/// The error names the argument, and nothing is sent.
#[tokio::test]
async fn a_time_that_is_none_is_named_like_its_argument() {
    let (fake, none) = (yard_unit(), f64::NAN);
    let unit = client_of(&fake);
    let path = std::env::temp_dir().join("nothing-is-written.ndjson");
    let asked = [
        refused(unit.visits(VisitPages::new().since(none)).take_vec(1).await),
        refused(unit.events(EventPages::new().since(none)).take_vec(1).await),
        refused(unit.export(ExportQuery::new().since(none)).take_vec(1).await),
        refused(unit.save(&path, ExportQuery::new().since(none)).await),
        refused(unit.record(&path, RecordQuery::new().since(none)).await),
        refused(unit.live(LiveQuery::new().since(none)).take_vec(1).await),
        refused(unit.follow(FollowQuery::new().since(none)).take_vec(1).await),
        refused(unit.wait_for("visit", WaitQuery::new().since(none)).await),
        refused(unit.streams.history("cam-a", FrameHistory::new().since(none)).take_vec(1).await),
        refused(unit.streams.frames("cam-a", FramesQuery::new().since(none)).take_vec(1).await),
        refused(unit.streams.packets("cam-a", PacketsQuery::new().since(none)).take_vec(1).await),
        refused(yard_of(&fake).follow(FollowQuery::new().since(none)).take_vec(1).await),
    ];
    assert!(asked.iter().all(|error| *error == invalid("since")), "{asked:?}");
    let asked = [
        refused(unit.visits(VisitPages::new().until(none)).take_vec(1).await),
        refused(unit.events(EventPages::new().until(none)).take_vec(1).await),
        refused(unit.export(ExportQuery::new().until(none)).take_vec(1).await),
        refused(unit.save(&path, ExportQuery::new().until(none)).await),
        refused(unit.streams.history("cam-a", FrameHistory::new().until(none)).take_vec(1).await),
    ];
    assert!(asked.iter().all(|error| *error == invalid("until")), "{asked:?}");
    assert_eq!(fake.requests().len(), 0, "{:?}", fake.requests());
}

#[tokio::test]
async fn a_closed_client_says_so() {
    let unit = client_of(&yard_unit());
    let same = unit.clone();
    unit.close();
    for closed in [same.api.get_root().await.map(drop), same.live(()).take_vec(1).await.map(drop)] {
        assert_eq!(error(closed).code, ErrorCode::StreamClosed);
    }
    assert_eq!(error(unit.api.get_root().await).message, "getRoot: the client is closed");
}

#[tokio::test]
async fn names_are_read_once() {
    let fake = yard_unit();
    let unit = client_of(&fake);
    fake.fail("listPlaces", Failure::new().status(404).code("not_found"));
    assert_eq!(unit.names().await.zone(Some("weighbridge"), "scale"), "scale");
    assert_eq!(unit.names().await.zone(Some("weighbridge"), "scale"), "Scale");
    assert_eq!(unit.names().await.gate(Some("weighbridge"), "barrier"), "Barrier");
    assert!(unit.names().await.is_unverified("yard-a"));
    assert_eq!(fake.requests().iter().filter(|seen| seen.operation == "listPlaces").count(), 2);
}

// ---- live -----------------------------------------------------------------------------------------------------------
#[tokio::test]
async fn live_messages() {
    let fake = yard_builder().stored(15).build();
    let messages = everything(client_of(&fake).live("weighbridge")).await;
    assert_eq!(kinds(&messages), BTreeSet::from(["visit", "event", "now", "alignment", "stream"]));
    let ids = ids(&messages);
    assert!(ids.is_sorted_by(|a, b| a < b) && ids[0] > 15);
    // they know what zones are called
    assert!(messages.iter().any(|m| m.kind() == "event" && m.describe().contains(" on Scale")));
    assert!(messages.iter().all(|m| m.data().is_object() && m.to_value()["kind"] == m.kind()));
}

#[tokio::test]
async fn live_survives_everything() {
    let fake = yard_builder().stored(30).chunk(7).build();
    fake.break_after("live", 4, 1);
    fake.bye_after("live", 5, 1, "max_age");
    let odd = "event: odd_kind\ndata: {}\n\nevent: visit\nid: 9999\ndata: {}\n\nevent: now\ndata: x\n\n: hb\n\n";
    fake.inject("live", 3, odd);
    let messages = everything(client_of(&fake).live(LiveQuery::new().since("2026-12-03T05:00:00Z"))).await;
    let recording = yard_recording();
    let logged = recording.messages.iter().filter(|m| m.kind() != "now").count() as i64;
    let ids = ids(&messages);
    assert_eq!(ids, (ids[0]..=logged).collect::<Vec<_>>());
    assert!(ids[0] > 1);
    let odd: Vec<&Message> = messages.iter().filter(|m| m.kind() == "odd_kind").collect();
    assert_eq!(odd.iter().map(|m| m.describe()).collect::<Vec<_>>(), ["odd kind"]);
    assert_eq!(kinds(&messages), BTreeSet::from(["visit", "event", "now", "alignment", "stream", "odd_kind"]));
    assert_eq!(fake.slept().len(), 2);
}

#[tokio::test]
async fn messages_of_streams() {
    let fake = yard_builder().stored(0).build();
    let messages = client_of(&fake).live(LiveQuery::new().kinds("stream")).take_vec(1).await.unwrap();
    let Message::Stream(m) = &messages[0] else { panic!("{messages:?}") };
    assert_eq!(m.stream.id, "cam-c");
}

#[tokio::test]
async fn a_log_that_forgot() {
    let fake = yard_builder().stored(40).build();
    fake.forget(20);
    let ask = LiveQuery::new().last_id(5).kinds(["visit", "event"]);
    let messages = everything(client_of(&fake).live(ask)).await;
    let Message::Gap(gap) = &messages[0] else { panic!("{messages:?}") };
    assert_eq!((gap.missed, messages[0].describe()), (Some(15), "15 messages missed".to_owned()));
    assert_eq!(ids(&messages)[0], 21);
}

#[tokio::test]
async fn live_without_resuming_ends() {
    let fake = yard_builder().stored(40).build();
    let unit = client_of(&fake);
    let once = || unit.live(LiveQuery::new().resume(false));
    fake.bye_after("live", 3, 1, "max_age");
    assert_eq!(once().all().await.unwrap().len(), 2);
    fake.break_after("live", 1, 1);
    assert_eq!(error(once().take_vec(1).await).code, ErrorCode::Transport);
    fake.fail("live", Failure::new().status(403).code("forbidden"));
    assert_eq!(error(unit.live(()).take_vec(1).await).code, ErrorCode::Forbidden);
    // after an error nothing more comes
    fake.fail("live", Failure::new().status(403).code("forbidden"));
    let mut messages = unit.live(());
    assert!(messages.next().await.unwrap().is_err());
    assert!(messages.next().await.is_none());
    assert_eq!(format!("{messages:?}"), "AsyncStream");
}

#[tokio::test]
async fn giving_up() {
    let fake = FakeUnit::new();
    fake.break_after("live", 1, 9);
    let gave_up = error(client_of(&fake).live(LiveQuery::new().max_reconnects(2)).take_vec(1).await);
    assert_eq!(gave_up.code, ErrorCode::StreamClosed);
    assert_eq!(gave_up.message, "gave up after 2 reconnects: transport: the connection broke");
    assert_eq!(std::error::Error::source(&gave_up).unwrap().to_string(), "transport: the connection broke");
    let fake = FakeUnit::new();
    fake.bye_after("live", 1, 9, "max_age");
    let gave_up = error(client_of(&fake).live(LiveQuery::new().max_reconnects(0)).take_vec(1).await);
    assert_eq!(gave_up.message, "gave up after 0 reconnects: the unit ends every connection at once");
    assert!(std::error::Error::source(&gave_up).is_none());
}

#[tokio::test]
async fn the_wait_before_connecting_again() {
    // no luck: every wait is the longest it may be; a connection that brought a message starts over
    let fake = FakeUnit::new();
    for kind in ["event", "visit"] {
        fake.publish(kind, if kind == "event" { make_event("stopped", json!({})) } else { closed() });
    }
    fake.disconnect("live", 1);
    let options = fake.options().random(|| 1.0);
    let unit = OutdoorsClient::new(options).unwrap();
    for (events, times) in [(1, 6), (2, 1), (1, 1)] {
        fake.break_after("live", events, times);
    }
    fake.fail("live", ());
    let messages = everything(unit.live(LiveQuery::new().last_id(0))).await;
    assert_eq!(ids(&messages), [1, 2]);
    let waits: Vec<f64> = fake.slept().iter().map(Duration::as_secs_f64).collect();
    assert_eq!(waits[0], 0.25);
    assert!(waits.windows(2).all(|two| two[1] <= two[0] * 2.0 && two[1] <= 5.0), "{waits:?}");
    assert!(waits.contains(&5.0), "{waits:?}");
}

fn closed() -> Value {
    json!({"change": "closed", "visit": make_visit(json!({}))})
}

#[tokio::test]
async fn a_stream_is_closed_when_it_is_dropped() {
    let fake = yard_builder().stored(40).build();
    let unit = client_of(&fake);
    let mut messages = unit.live(());
    messages.next().await.unwrap().unwrap();
    assert_eq!(fake.open_streams(), 1);
    drop(messages);
    assert_eq!(fake.open_streams(), 0);
    assert_eq!(unit.live(()).take_vec(3).await.unwrap().len(), 3);
    assert_eq!(fake.open_streams(), 0);
    // it is a `futures::Stream` too
    let two: Vec<Result<Message>> = StreamExt::take(unit.live(()), 2).collect().await;
    assert_eq!(two.len(), 2);
    assert_eq!(fake.open_streams(), 0);
}

#[tokio::test]
async fn following() {
    let fake = yard_builder().stored(40).build();
    fake.break_after("live", 5, 3);
    let unit = client_of(&fake);
    let reports = everything(unit.follow(FollowQuery::new().since("2026-10-27"))).await;
    let ids: BTreeSet<&str> = reports.iter().map(|r| r.id()).collect();
    assert_eq!((reports.len(), ids.len()), (17, 17));
    assert_eq!(refused(unit.follow(FollowQuery::new().kind("boat")).next().await.unwrap()), invalid("kind"));
    assert_eq!(refused(unit.follow(FollowQuery::new().since(f64::NAN)).next().await.unwrap()), invalid("since"));
    let fake = yard_builder().stored(10).build();
    let ask = FollowQuery::new().place("weighbridge").stream("cam-c").kind("vehicle");
    let reports = everything(client_of(&fake).follow(ask)).await;
    let ids: Vec<&str> = reports.iter().map(|r| r.id()).collect();
    assert_eq!(ids, ["weighbridge-V000018", "weighbridge-V000022", "weighbridge-V000021"]);
    let fake = yard_builder().stored(10).build();
    let on_it = everything(client_of(&fake).follow(FollowQuery::new().zone("scale"))).await;
    assert!(on_it.iter().all(|r| r.visit.zones.iter().any(|z| z.zone == "scale")) && !on_it.is_empty());
}

#[tokio::test]
async fn following_a_unit_whose_first_connection_says_nothing() {
    let ask = || FollowQuery::new().since("-1h");
    let silent = |piece: Result<bytes::Bytes>| reply(200, Body::of_pieces(stream::iter([piece])));
    let broke = || OutdoorsError::new(ErrorCode::Transport, "the connection broke");
    let wrong = "data: ".to_owned() + &"x".repeat(100);
    let firsts: Vec<Response> = vec![
        reply(200, Body::of_bytes("")),
        silent(Ok("event: bye\ndata: {}\n\n".into())),
        silent(Ok("event: hello\ndata: x\n\n".into())),
        silent(Ok(wrong.into())),
        silent(Err(broke())),
    ];
    for first in firsts {
        let fake = FakeUnit::new();
        fake.publish("visit", closed());
        fake.reply("live", first);
        let reports = everything(client_of(&fake).follow(ask())).await;
        assert_eq!(reports.iter().map(|r| r.id()).collect::<Vec<_>>(), ["weighbridge-V000001"]);
    }
    let fake = FakeUnit::new();
    fake.bye_after("live", 0, 1, "max_age");
    fake.publish("visit", closed());
    assert_eq!(everything(client_of(&fake).follow(ask())).await.len(), 1);
    // a unit that is starting is asked again
    let fake = FakeUnit::new();
    fake.publish("visit", closed());
    fake.fail("live", Failure::new().times(2));
    assert_eq!(everything(client_of(&fake).follow(ask())).await.len(), 1);
    assert_eq!(fake.slept().len(), 2);
}

#[tokio::test]
async fn watching() {
    let fake = yard_builder().stored(60).build();
    let people = everything(client_of(&fake).watch("weighbridge", WatchQuery::new().kind("person"))).await;
    assert!(people.iter().all(|now| now.vehicles == 0));
    assert_eq!(people.len(), 6);
    let unit = client_of(&fake);
    assert_eq!(
        refused(unit.watch("weighbridge", WatchQuery::new().kind("boat")).next().await.unwrap()),
        invalid("kind")
    );
}

#[tokio::test]
async fn waiting_for_something() {
    let fake = FakeUnit::new();
    let unit = client_of(&fake);
    fake.on_idle(|fake| {
        fake.publish("stream", json!({"id": "cam-a", "place": "weighbridge"}));
        fake.publish("event", make_event("stopped", json!({"zone": "scale"})));
        Ok(())
    });
    let message = unit.wait_for("stopped", ()).await.unwrap();
    assert_eq!(message.describe(), "2026-12-03 05:32:00Z weighbridge-V000001 stopped on Scale");
    fake.on_idle(|fake| {
        fake.publish("visit", closed());
        Ok(())
    });
    assert_eq!(unit.wait_for("visit".to_owned(), WaitQuery::new().place("weighbridge")).await.unwrap().kind(), "visit");
    let big = |m: &Message| matches!(m, Message::Visit(m) if m.visit.type_.as_deref() == Some("semi_trailer"));
    let ask = WaitQuery::new().kinds("visit").since("2026-12-03").stream("cam-a").timeout(Duration::from_secs(5));
    assert!(big(&unit.wait_for(What::fits(big), ask).await.unwrap()));
    // an event that is not there: other messages do not fit
    let mut messages = 0;
    fake.on_idle(move |fake| {
        messages += 1;
        fake.publish(if messages < 3 { "visit" } else { "event" }, if messages < 3 { closed() } else { left() });
        Ok(())
    });
    let ask = || WaitQuery::new().kinds(["visit", "event"]);
    assert_eq!(unit.wait_for("left", ask()).await.unwrap().kind(), "event");
    fake.on_idle(|fake| {
        fake.publish("visit", closed());
        fake.publish("event", left());
        Ok(())
    });
    assert_eq!(unit.wait_for("event", ask()).await.unwrap().kind(), "event");
    assert_eq!(fake.open_streams(), 0);
    let asked = fake.requests().into_iter().filter(|seen| seen.operation == "live");
    let asked: Vec<String> = asked.map(|mut seen| seen.params.remove("kinds").unwrap_or_default()).collect();
    assert_eq!(asked, ["event", "visit", "visit", "visit,event", "visit,event"]);
}

fn left() -> Value {
    make_event("left", json!({"data": {"duration_s": 5}}))
}

#[tokio::test(start_paused = true)]
async fn waiting_in_vain() {
    let answer = |request: &Request| {
        let quiet = stream::iter([Ok(": hb\n\n".into())]).chain(stream::pending());
        let live = request.url.contains("/live");
        Ok(if live { reply(200, Body::of_pieces(quiet)) } else { reply(404, Body::of_bytes("no names")) })
    };
    let unit = client_with(Answers(answer));
    let late = error(unit.wait_for("stopped", WaitQuery::new().timeout(Duration::from_millis(50))).await);
    assert_eq!((late.code, late.message.as_str()), (ErrorCode::Timeout, "waited 0.05 s for a 'stopped' event"));
    let late = |what: What| unit.wait_for(what, WaitQuery::new().timeout(Duration::from_secs(10)));
    assert_eq!(error(late("now".into()).await).message, "waited 10 s for a now message");
    assert_eq!(error(late(What::fits(|_| true)).await).message, "waited 10 s for a message that fits");
    // a stream that is silent for longer than 15 s counts as broken, and is opened again
    let late = error(unit.wait_for("stopped", WaitQuery::new().timeout(Duration::from_secs(120))).await);
    assert_eq!(late.code, ErrorCode::Timeout);
}

#[tokio::test(start_paused = true)]
async fn silence() {
    let quiet = || reply(200, Body::of_pieces(stream::pending()));
    let unit = client_with(Answers(move |_: &Request| Ok(quiet())));
    assert_eq!(error(unit.api.get_root().await).to_string(), "transport: getRoot: nothing came for 10 s");
    let broke = error(unit.api.live(()).next().await.unwrap());
    assert_eq!(broke.to_string(), "transport: nothing came for 15 s");
    // no reply at all
    #[derive(Clone)]
    struct Never;
    impl Transport for Never {
        fn send(&self, _: Request) -> BoxFuture<'static, Result<Response>> {
            Box::pin(std::future::pending())
        }
    }
    let options = ClientOptions::new().url("http://unit").transport(Never).retries(0);
    let options = options.timeout(Duration::from_millis(1500)).stream_timeout(Duration::from_secs(3));
    let unit = OutdoorsClient::new(options).unwrap();
    assert_eq!(error(unit.api.get_root().await).message, "getRoot: nothing came for 1.5 s");
    assert_eq!(error(unit.api.export_log(()).next().await.unwrap()).message, "exportLog: nothing came for 3 s");
}

// ---- history and frames ---------------------------------------------------------------------------------------------
#[tokio::test]
async fn history_page_by_page() {
    let unit = client_of(&yard_unit());
    let ask = VisitPages::new().place("weighbridge").stream("cam-a").kind("all").state("closed").complete(true);
    let ask = ask.since("2026-12-03").until("2026-12-03").order("desc").limit(3);
    let visits = unit.visits(ask).all().await.unwrap();
    let ids: Vec<&str> = visits.iter().map(|v| v.id.as_str()).collect();
    assert_eq!(ids, ["weighbridge-V000020", "weighbridge-V000018", "weighbridge-P000003"]);
    let loaded = VisitPages::new().type_("semi_trailer").load("loaded").min_s(0.0);
    assert_eq!(unit.visits(loaded).all().await.unwrap().len(), 3);
    let on_it = unit.visits(VisitPages::new().zone("scale")).all().await.unwrap();
    assert!(!on_it.is_empty() && on_it.iter().all(|v| v.zones.iter().any(|z| z.zone == "scale")));
    assert_eq!(unit.visits("north-gate").all().await.unwrap().len(), 2);
    let events = unit.events(EventPages::new().visit(VISIT).kind("stopped").place("weighbridge")).all().await.unwrap();
    let said: Vec<String> = events.iter().map(|e| e.describe()).collect();
    assert_eq!(said, ["2026-12-03 05:31:40Z weighbridge-V000017 stopped on Scale"]);
    let one = EventPages::new().stream("cam-b").since("-3d").until("now").order("desc").limit(1);
    assert_eq!(unit.events(one).all().await.unwrap().len(), 1);
    assert_eq!(unit.events("north-gate").all().await.unwrap().len(), 1);
    assert_eq!(unit.path(VISIT, 2.5).await.unwrap().units.as_deref(), Some("m"));
    let lines = ExportQuery::new().place("weighbridge").since("-1h").until("now").kinds(["event"]);
    let lines = unit.export(lines).all().await.unwrap();
    let header: Value = serde_json::from_str(&lines[0]).unwrap();
    assert_eq!(header["kinds"], json!(["event"]));
    for wrong in [
        refused(unit.visits(VisitPages::new().limit(0)).all().await),
        refused(unit.events(EventPages::new().limit(0)).all().await),
        refused(unit.streams.history("cam-a", FrameHistory::new().limit(0)).all().await),
    ] {
        assert_eq!(wrong, invalid("limit"));
    }
    assert_eq!(refused(unit.visits(VisitPages::new().kind("boat")).all().await), invalid("kind"));
    assert_eq!(refused(unit.visits(VisitPages::new().since(f64::NAN)).all().await), invalid("since"));
    assert_eq!(format!("{unit:?} {:?}", unit.streams), "OutdoorsClient(http://fake) Streams(http://fake)");
}

#[tokio::test]
async fn pages_that_go_round() {
    let page = r#"{"items": [], "next": "c"}"#;
    let unit = client_with(Answers(move |_: &Request| Ok(reply(200, Body::of_bytes(page)))));
    let error = error(unit.visits(()).all().await);
    assert_eq!(
        (error.code, error.message.as_str()),
        (ErrorCode::Decode, "listVisits: the unit gives the same page again")
    );
}

/// A unit that gives more than it was asked for.
#[tokio::test]
async fn no_more_than_asked_for() {
    let items: Vec<Value> = ["a", "b", "c"].map(|id| make_visit(json!({"id": id}))).into();
    let page = json!({"items": items, "next": "x"}).to_string();
    let unit = client_with(Answers(move |_: &Request| Ok(reply(200, Body::of_bytes(page.clone())))));
    for (limit, ids) in [(2, "ab"), (3, "abc"), (4, "abca")] {
        let found = unit.visits(VisitPages::new().limit(limit)).all().await.unwrap();
        assert_eq!(found.into_iter().map(|v| v.id).collect::<String>(), ids);
    }
}

#[tokio::test]
async fn an_export_of_a_unit_that_is_starting() {
    let fake = FakeUnit::new();
    fake.fail("exportLog", Failure::new().times(2));
    assert_eq!(client_of(&fake).export(()).all().await.unwrap().len(), 1);
    assert_eq!(fake.slept().len(), 2);
}

#[tokio::test]
async fn an_export_without_a_last_line_end() {
    let fake = FakeUnit::new();
    fake.reply("exportLog", reply(200, Body::of_bytes("a\nb")));
    assert_eq!(client_of(&fake).export(()).all().await.unwrap(), ["a", "b"]);
    let pieces = ["a", "b\n\nc", "\n"].map(|piece| Ok(piece.into()));
    fake.reply("exportLog", reply(200, Body::of_pieces(stream::iter(pieces))));
    assert_eq!(client_of(&fake).export(()).all().await.unwrap(), ["ab", "c"]);
}

#[tokio::test]
async fn frames_of_a_stream() {
    let fake = yard_builder().frames("cam-a", &frames()).stored_frames(8).build();
    fake.break_after("streamFrames", 4, 1);
    let unit = client_of(&fake);
    let recordings = unit.streams.list(ListStreams::new().place("north-gate").kind("recording")).await.unwrap();
    assert_eq!(recordings.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["gate-b"]);
    let seen = everything(unit.streams.frames("cam-a", FramesQuery::new().since("2026-12-03T06:57:00Z"))).await;
    assert_eq!(seen.iter().map(|f| f.g).collect::<Vec<_>>(), (26341..26366).collect::<Vec<_>>());
    let stored = FrameHistory::new().since("2026-12-03").until("now").every(1.0).layers("clean").limit(3);
    let stored = unit.streams.history("cam-a", stored).all().await.unwrap();
    assert_eq!(stored.iter().map(|f| f.g).collect::<Vec<_>>(), [26341, 26346, 26351]);
    let packets = everything(unit.streams.packets("cam-a", PacketsQuery::new().since("2026-12-03T06:57:04Z"))).await;
    let numbers: Vec<i64> = packets.iter().map(|packet| packet["g"].as_i64().unwrap()).collect();
    assert_eq!(numbers, [26361, 26362, 26363, 26364, 26365]);
    assert_eq!(unit.streams.picture("cam-a", "now").await.unwrap().source, "cam-a");
    assert_eq!(
        refused(unit.streams.history("cam-a", FrameHistory::new().since(f64::NAN)).all().await),
        invalid("since")
    );
    assert_eq!(refused(unit.streams.picture("cam-a", "soon").await), invalid("at"));
}

#[tokio::test]
async fn frames_that_are_none() {
    let fake = yard_builder().frames("cam-a", &frames()).stored_frames(20).build();
    fake.inject("streamFrames", 1, "event: frame\ndata: x\n\nevent: odd\ndata: {}\n\n");
    fake.bye_after("streamFrames", 3, 1, "max_age");
    let unit = client_of(&fake);
    let seen = unit.api.stream_frames("cam-a", ()).all().await.unwrap();
    assert_eq!(seen.iter().map(|f| f.g).collect::<Vec<_>>(), [26361, 26362]);
    assert_eq!(everything(unit.streams.packets("cam-a", ())).await.len(), 3);
}

#[tokio::test]
async fn frames_without_resuming_end() {
    let fake = yard_builder().frames("cam-a", &frames()).stored_frames(20).build();
    fake.bye_after("streamFrames", 2, 1, "max_age");
    let once = client_of(&fake).streams.frames("cam-a", FramesQuery::new().resume(false));
    assert_eq!(once.all().await.unwrap().iter().map(|f| f.g).collect::<Vec<_>>(), [26361]);
    fake.fail("streamFrames", Failure::new().status(404).code("not_found"));
    assert_eq!(error(client_of(&fake).streams.frames("cam-a", ()).next().await.unwrap()).code, ErrorCode::NotFound);
}

#[tokio::test]
async fn frames_without_packets() {
    let plain: Vec<Value> = frames().into_iter().map(without_raw).collect();
    let fake = yard_builder().frames("cam-a", &plain).build();
    let packets = client_of(&fake).streams.packets("cam-a", PacketsQuery::new().since("2026-12-03T06:57:00Z"));
    assert_eq!(everything(packets).await, Vec::<Value>::new());
}

fn without_raw(mut frame: Value) -> Value {
    frame.as_object_mut().unwrap().remove("raw");
    frame
}

#[tokio::test]
async fn frames_with_time_between_them() {
    let fake = yard_builder().frames("cam-a", &frames()).stored_frames(10).build();
    let ask = FramesQuery::new().since("2026-12-03T06:57:00Z").every(1.0).max_reconnects(3);
    let seen = everything(client_of(&fake).streams.frames("cam-a", ask)).await;
    let times: Vec<i64> = seen.iter().map(|f| f.time.ms()).collect();
    assert!(times.windows(2).all(|two| two[1] - two[0] >= 999), "{times:?}");
    assert_eq!(seen.len(), 5);
    // from 0 (every frame) to a day; anything else is refused before anything is asked
    for every in [-1.0, 86_400.5, f64::NAN, f64::INFINITY] {
        let asked = fake.requests().len();
        let mut wrong = client_of(&fake).streams.frames("cam-a", FramesQuery::new().every(every));
        let refused = wrong.next().await.unwrap().unwrap_err();
        assert_eq!((refused.field.as_deref(), fake.requests().len()), (Some("every"), asked), "{every}");
        assert_eq!(refused.message, "every is a number of seconds from 0 to 86400");
    }
}

// ---- replies --------------------------------------------------------------------------------------------------------
#[tokio::test]
async fn code_that_makes_its_own_client() {
    let fake = yard_unit();
    fake.fail("getRoot", ());
    let using = use_fake(&fake);
    let unit = OutdoorsClient::new(()).unwrap();
    assert_eq!(unit.url(), "http://outdoors-orin.local:8130");
    assert_eq!(unit.api.get_root().await.unwrap().unit_id.as_deref(), Some("yard-unit"));
    assert_eq!(fake.slept().len(), 1);
    // an inner fake is used for as long as it lives
    let other = FakeUnit::new();
    let inner = use_fake(&other);
    OutdoorsClient::new(()).unwrap().api.get_health().await.unwrap();
    drop(inner);
    OutdoorsClient::new(()).unwrap().api.get_health().await.unwrap();
    assert_eq!((other.requests().len(), fake.requests().len()), (1, 3));
    drop(using);
}

#[tokio::test]
async fn replies_that_break() {
    let broken = |status: u16| {
        let pieces = || [Ok("{".into()), Err(OutdoorsError::new(ErrorCode::Transport, "cut off"))];
        client_with(Answers(move |_: &Request| Ok(reply(status, Body::of_pieces(stream::iter(pieces()))))))
    };
    assert_eq!(error(broken(200).api.get_root().await).to_string(), "transport: getRoot: cut off");
    let refused = error(broken(403).api.get_root().await);
    assert_eq!((refused.code, refused.message.as_str()), (ErrorCode::Forbidden, "HTTP 403"));
    let refused = error(broken(400).api.get_root().await);
    assert_eq!((refused.code, refused.message.as_str()), (ErrorCode::InvalidParam, "HTTP 400"));
    let refused = error(broken(403).live(()).next().await.unwrap());
    assert_eq!((refused.code, refused.message.as_str()), (ErrorCode::Forbidden, "HTTP 403"));
}

#[tokio::test]
async fn documents_that_are_none() {
    let fake = FakeUnit::new();
    let unit = client_of(&fake);
    fake.reply("getOpenApi", reply(200, Body::of_bytes("[]")));
    assert_eq!(error(unit.api.get_open_api().await).to_string(), "decode: getOpenApi: not a JSON object");
    fake.reply("getRoot", reply(200, Body::of_bytes("<html>")));
    assert!(error(unit.api.get_root().await).message.starts_with("getRoot: the reply is not JSON ("));
    fake.reply("getRoot", reply(200, Body::of_bytes(vec![0xff])));
    assert_eq!(error(unit.api.get_root().await).code, ErrorCode::Decode);
    fake.reply("getStreamPicture", reply(200, Body::of_bytes("")));
    let empty = error(unit.api.get_stream_picture("cam-a", ()).await);
    assert_eq!(empty.to_string(), "HTTP 200 decode: picture of cam-a: the reply is empty");
    fake.reply("getStreamPicture", Response::new(200, headers([("X-OM3-Time", "soon")]), Body::of_bytes("jpeg")));
    assert_eq!(unit.api.get_stream_picture("cam-a", ()).await.unwrap().time, None);
}

#[tokio::test]
async fn a_stream_of_the_fake_is_read_to_its_end() {
    let fake = yard_builder().stored(50).build();
    let unit = client_of(&fake);
    assert!(read_all(unit.live(())).await.unwrap().len() > 10);
    assert_eq!(read_all(unit.visits(())).await.unwrap().len(), 19);
    fake.fail("listVisits", Failure::new().status(500).code("internal"));
    assert_eq!(error(read_all(unit.visits(())).await).code, ErrorCode::Internal);
    let names = unit.names().await;
    assert!(Arc::strong_count(&names) >= 1);
}
