//! Simple mode on a fake unit.

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use pdigger_outdoors_sdk::testing::{Failure, FakeUnit, is_exhausted, make_event, make_visit, read_all, use_fake};
use pdigger_outdoors_sdk::transport::{Body, Request, Transport};
use pdigger_outdoors_sdk::{
    AsyncStream, ClientOptions, CountsQuery, ErrorCode, EventsQuery, FollowQuery, NowQuery, OutdoorsError,
    PictureQuery, Replay, SaveQuery, VisitReport, VisitsQuery, When, Yard, blocking,
};
use serde_json::json;

use crate::client::{Answers, reply};
use crate::support::{Folder, VISIT, empty_unit, error, invalid, refused, yard_builder, yard_of, yard_unit};

fn ids(visits: &[VisitReport]) -> Vec<&str> {
    visits.iter().map(VisitReport::id).collect()
}

#[test]
fn the_address() {
    let address = |options: ClientOptions| Yard::new(options).map(|yard| yard.url().to_owned());
    assert_eq!(address(().into()).unwrap(), "http://outdoors-orin.local:8130");
    assert_eq!(address("unit:8131/api/v3/".into()).unwrap(), "http://unit:8131");
    assert_eq!(address("https://unit/behind/proxy/".to_owned().into()).unwrap(), "https://unit/behind/proxy");
    for wrong in ["ftp://unit", "http://", "http://unit?x=1", "http://unit#x", "http://uni t:port", "http://unit:abc"] {
        assert_eq!(refused(address(wrong.into())), invalid("url"), "{wrong}");
    }
    let wrong = error(address("ftp://unit".into()));
    assert_eq!(wrong.message, "not an address like http://outdoors-orin.local:8130: 'ftp://unit'");
    assert_eq!(format!("{:?}", Yard::new("unit:8131").unwrap()), "Yard(http://unit:8131)");
}

#[tokio::test]
async fn what_is_sent() {
    let fake = yard_unit();
    let yard = Yard::new(fake.options().token("secret").header("X-Site", "south").header("x-site", "north")).unwrap();
    assert_eq!(yard.about().await.unwrap().unit_name.as_deref(), Some("Yard unit"));
    let seen = fake.requests().remove(0);
    assert_eq!((seen.operation.as_str(), seen.path.as_str(), seen.params.len()), ("getRoot", "/api/v3/", 0));
    let header = |name| seen.headers.get(name);
    assert_eq!((header("authorization"), header("X-SITE")), (Some("Bearer secret"), Some("north")));
    let agent = format!("pdigger-outdoors-sdk-rust/{}", pdigger_outdoors_sdk::VERSION);
    assert_eq!((header("user-agent"), header("accept")), (Some(agent.as_str()), Some("application/json")));
    assert_eq!(header("last-event-id"), None);
    let yard = Yard::new(fake.options().token("").header("User-Agent", "mine")).unwrap();
    yard.about().await.unwrap();
    let seen = fake.requests().remove(1);
    assert_eq!((seen.headers.get("authorization"), seen.headers.get("User-Agent")), (None, Some("mine")));
}

#[tokio::test]
async fn a_closed_yard_says_so() {
    let yard = yard_of(&yard_unit());
    let narrowed = yard.place("weighbridge");
    yard.close();
    assert_eq!(error(yard.about().await).code, ErrorCode::StreamClosed);
    assert_eq!(error(narrowed.now(()).await).code, ErrorCode::StreamClosed);
}

#[tokio::test]
async fn places_and_streams() {
    let yard = yard_of(&yard_unit());
    let places = yard.places().await.unwrap();
    assert_eq!(places.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["weighbridge", "loading-yard", "north-gate"]);
    let streams = async |yard: Yard| yard.streams().await.unwrap().into_iter().map(|s| s.id).collect::<Vec<_>>();
    assert_eq!(streams(yard.clone()).await, ["cam-a", "cam-b", "cam-c", "yard-a", "gate-a", "gate-b"]);
    assert_eq!(streams(yard.place("north-gate")).await, ["gate-a", "gate-b"]);
    assert_eq!(streams(yard.stream("cam-b")).await, ["cam-b"]);
    assert_eq!(yard.place("north-gate").places().await.unwrap().into_vec()[0].id, "north-gate");
    let of_camera = yard.stream("cam-b").places().await.unwrap();
    assert_eq!((of_camera.len(), of_camera[0].id.as_str()), (1, "weighbridge"));
    assert_eq!(places.to_value()["items"][0]["id"], "weighbridge");
    assert_eq!(yard.streams().await.unwrap().to_value()["items"][5]["id"], "gate-b");
    assert_eq!(yard.place("weighbridge").alignment(None).await.unwrap().state, "aligned");
    assert_eq!(yard.alignment("loading-yard").await.unwrap().state, "single");
    assert_eq!(yard.stream("gate-b").alignment(None).await.unwrap().place, "north-gate");
}

#[tokio::test]
async fn a_stream_of_a_place() {
    let fake = yard_unit();
    let of_a = VisitsQuery::new().stream("cam-a");
    assert_eq!(yard_of(&fake).place("weighbridge").visits(of_a).await.unwrap().len(), 6);
    let asked = fake.requests().into_iter().find(|seen| seen.operation == "listVisits").unwrap().params;
    assert_eq!((asked["place"].as_str(), asked["stream"].as_str()), ("weighbridge", "cam-a"));
}

#[tokio::test]
async fn several_places_must_be_told_apart() {
    let several = error(yard_of(&yard_unit()).now(()).await);
    assert_eq!((several.code, several.field.as_deref()), (ErrorCode::WhichPlace, Some("place")));
    assert_eq!(several.message, "there are several places, say which one: loading-yard, north-gate, weighbridge");
    let none = error(yard_of(&empty_unit(r#"{"schema":"om3-record-1"}"#)).now(()).await);
    assert_eq!((none.code, none.message.as_str()), (ErrorCode::NoData, "there is no place"));
}

#[tokio::test]
async fn now_and_then() {
    let fake = yard_unit();
    let yard = yard_of(&fake).place("weighbridge");
    let now = yard.now(()).await.unwrap();
    assert_eq!((now.place.as_str(), now.live, now.vehicles), ("weighbridge", true, 1));
    let then = yard.at("2026-12-03T05:33:00Z", ()).await.unwrap();
    assert!(!then.live);
    assert_eq!(
        then.describe(),
        "weighbridge, 2026-12-03 05:33:00Z, from history: 1 vehicle, 1 person\n  \
         person weighbridge-P000003, seen by cam-a and cam-b\n  \
         semi-trailer weighbridge-V000017, standing for 1 min 20 s, on Scale, 50-75 % full, seen by cam-a and cam-b"
    );
    let people = yard.at("2026-12-03T05:33:00Z", NowQuery::new().kind("person")).await.unwrap();
    assert_eq!((people.vehicles, people.people), (0, 1));
    let of_camera = yard_of(&fake).stream("cam-c").at("2026-12-03T05:33:00Z", ()).await.unwrap();
    assert_eq!(of_camera.describe(), "weighbridge, 2026-12-03 05:33:00Z, from history: nothing there");
    let all = fake.requests();
    let asked: Vec<_> = all.iter().filter(|seen| seen.operation == "getNow").map(|seen| json!(seen.params)).collect();
    let at = "2026-12-03T05:33:00Z";
    assert_eq!(asked, [json!({}), json!({"at": at}), json!({"at": at, "kind": "person"}), json!({"at": at})]);
    // what zones are called is read once for a yard and all that is narrowed from it
    assert_eq!(all.iter().filter(|seen| seen.operation == "listPlaces").count(), 2);
    // arguments are checked before anything is sent
    let before = fake.requests().len();
    assert_eq!(refused(yard_of(&fake).now(NowQuery::new().kind("boat")).await), invalid("kind"));
    assert_eq!(refused(yard_of(&fake).at(f64::NAN, ()).await), invalid("at"));
    assert_eq!(refused(yard_of(&fake).watch(NowQuery::new().kind("boat")).next().await.unwrap()), invalid("kind"));
    assert_eq!(fake.requests().len(), before);
}

#[tokio::test]
async fn a_place_without_data_yet() {
    assert_eq!(yard_of(&FakeUnit::new()).now(()).await.unwrap().describe(), "weighbridge: no data yet");
}

#[tokio::test]
async fn names_that_cannot_be_read_are_asked_for_again() {
    let fake = yard_unit();
    let yard = yard_of(&fake);
    for (failing, said) in
        [(Some("listPlaces"), "on scale, "), (Some("listStreams"), "on scale, "), (None, "on Scale, ")]
    {
        if let Some(failing) = failing {
            fake.fail(failing, Failure::new().status(404).code("not_found"));
        }
        let then = yard.at("2026-12-03T05:33:00Z", "weighbridge").await.unwrap();
        assert!(then.describe().contains(said), "{failing:?}");
    }
}

#[tokio::test]
async fn watching() {
    let fake = yard_builder().stored(60).build();
    let yard = yard_of(&fake);
    let mut seen = yard.watch(NowQuery::new().place("weighbridge").kind("vehicle"));
    for _ in 0..3 {
        let now = seen.next().await.unwrap().unwrap();
        assert_eq!((now.place.as_str(), now.people), ("weighbridge", 0));
    }
    assert_eq!(fake.open_streams(), 1);
    drop(seen);
    assert_eq!(fake.open_streams(), 0);
    let asked = fake.requests().into_iter().find(|seen| seen.operation == "live").unwrap();
    assert_eq!(json!(asked.params), json!({"place": "weighbridge", "kinds": "now"}));
    let now = yard.stream("cam-b").watch(()).next().await.unwrap().unwrap();
    assert!(now.objects.iter().all(|o| o.cameras.iter().any(|c| c == "cam-b") || o.tracks.contains_key("cam-b")));
    assert_eq!(error(yard.watch(()).next().await.unwrap()).code, ErrorCode::WhichPlace);
}

#[tokio::test]
async fn visits() {
    let yard = yard_of(&yard_unit());
    let all = yard.visits(()).await.unwrap();
    assert_eq!((all.len(), all[0].id()), (16, "loading-yard-V000001"));
    let found = async |query: VisitsQuery| {
        let visits = yard.visits(query).await.unwrap();
        visits.iter().map(|visit| visit.id().to_owned()).collect::<Vec<_>>()
    };
    let q = VisitsQuery::new;
    assert_eq!(found(q().limit(2)).await, ["weighbridge-V000026", "weighbridge-V000027"]);
    let people = ["weighbridge-P000003", "weighbridge-P000004", "weighbridge-P000005"];
    assert_eq!(found(q().kind("person")).await, people);
    assert_eq!(found(q().kind("all")).await.len(), 19);
    assert_eq!(found("weighbridge".into()).await.len(), 10);
    assert_eq!(yard.place("weighbridge").visits(()).await.unwrap().len(), 10);
    assert_eq!(yard.stream("cam-c").visits(()).await.unwrap().len(), 3);
    assert_eq!(yard.place("weighbridge").visits(q().stream("cam-c")).await.unwrap().len(), 3);
    assert_eq!(yard.stream("cam-c").visits("north-gate").await.unwrap().len(), 2);
    assert_eq!(found(q().state("merged")).await, ["weighbridge-V000024"]);
    assert_eq!(found(q().state("open")).await, ["weighbridge-V000027"]);
    let trucks = yard.visits(q().type_("semi_trailer")).await.unwrap();
    assert!(trucks.iter().all(|v| v.type_() == Some("semi_trailer")) && trucks.len() == 4);
    assert!(yard.visits(q().complete(true)).await.unwrap().iter().all(VisitReport::complete));
    assert!(!yard.visits(q().complete(false)).await.unwrap().iter().any(VisitReport::complete));
    assert_eq!(found(q().min_s(3600.5).load("covered")).await, ["loading-yard-V000001"]);
    let on_scale = |v: &&VisitReport| v.visit.zones.iter().any(|z| z.zone == "scale");
    let on_it: Vec<String> = all.iter().filter(on_scale).map(|v| v.id().to_owned()).collect();
    assert!(!on_it.is_empty() && on_it.len() < 16);
    assert_eq!(found(q().zone("scale")).await, on_it);
    assert_eq!(ids(&yard.place("weighbridge").visits(q().zone("scale")).await.unwrap()), on_it);
    assert_eq!(refused(yard.visits(q().zone("nowhere")).await), invalid("zone"));
    assert_eq!(found(q().day("2026-10-27")).await.len(), 4);
    assert_eq!(found(q().last("1h")).await.len(), 9);
    let ten = q().since("2026-12-03T06:00:00Z");
    assert_eq!(found(ten.clone().until("2026-12-03T06:10:00Z")).await.len(), 5);
    assert_eq!(found(ten.until("2026-12-03T06:09:59.999Z")).await.len(), 4);
    assert!(all.summary().describe().starts_with("16 visits (16 vehicles)"));
    let none = yard.visits(q().type_("tractor").load("empty")).await.unwrap();
    assert_eq!((none.describe().as_str(), none.summary().describe().as_str()), ("no visits", "no visits"));
    assert_eq!(refused(yard.visits(q().last("1h").day("2026-10-27")).await), invalid("last"));
    assert_eq!(refused(yard.visits(q().limit(0)).await), invalid("limit"));
    assert_eq!(refused(yard.visits(q().kind("boat")).await), invalid("kind"));
    // a list of results is a list: by reference, by value, and all at once
    assert_eq!((&all).into_iter().count(), all.clone().into_vec().len());
    assert_eq!(all, yard.visits(q().limit(200)).await.unwrap());
}

#[tokio::test]
async fn one_visit() {
    let yard = yard_of(&yard_unit());
    let report = yard.visit(VISIT).await.unwrap();
    assert_eq!(
        report.describe(),
        "semi-trailer weighbridge-V000017, 2026-12-03 05:31:20Z to 05:34:02Z (2 min 42 s), complete\n  \
         looks: white cab, silver body, 2 trailers\n  \
         load: 50-75 % full when it came, empty when it left (unloaded here, 81 % sure)\n  \
         stopped 1 min 58 s on Scale, whole vehicle on it\n  \
         on Queue for 7 s, no stop there\n  \
         crossed Barrier at 05:33:50Z (left to right)\n  \
         seen by 2 cameras: cam-a, cam-b"
    );
    let row = report.to_value();
    assert_eq!(row["text"], report.describe());
    assert_eq!((report.id(), report.place(), report.kind()), (VISIT, Some("weighbridge"), Some("vehicle")));
    assert_eq!((report.type_(), report.noun().as_str()), (Some("semi_trailer"), "semi-trailer"));
    assert_eq!((report.state(), report.complete(), report.duration_s()), ("closed", true, Some(161.8)));
    assert_eq!((&row["start"], &row["end"]), (&json!("2026-12-03T05:31:20.250Z"), &json!("2026-12-03T05:34:02.050Z")));
    assert_eq!(report.start().to_string(), "2026-12-03T05:31:20.250Z");
    assert_eq!(report.end().unwrap().to_string(), "2026-12-03T05:34:02.050Z");
    assert_eq!((report.load_came().as_deref(), report.load_left().as_deref()), (Some("50-75 % full"), Some("empty")));
    assert_eq!((report.load().as_deref(), report.load_change()), (Some("50-75 % full"), Some("unloaded_here")));
    assert_eq!((report.load_sure(), report.cargo(), report.clock_verified()), (Some(0.81), None, true));
    assert_eq!((report.why(), report.notes(), report.doubts().len()), (vec![], vec![], 0));
    assert_eq!(
        (report.stops().len(), report.stopped_s(), report.passes().len(), report.gates().len()),
        (1, 118.2, 1, 1)
    );
    assert_eq!(report.cameras(), ["cam-a", "cam-b"]);
    let noted = yard.visit("weighbridge-V000019").await.unwrap();
    assert_eq!((noted.why(), noted.notes()), (vec![], vec!["only one camera saw it where two should".to_owned()]));
    let nominal = yard.visit("loading-yard-V000001").await.unwrap();
    assert!(!nominal.clock_verified());
    let none = error(yard.visit("nothing").await);
    assert_eq!((none.code, none.status, none.field.as_deref()), (ErrorCode::NotFound, Some(404), Some("visit")));
}

async fn followed(stream: AsyncStream<VisitReport>) -> Vec<String> {
    read_all(stream).await.unwrap().iter().map(|report| report.id().to_owned()).collect()
}

#[tokio::test]
async fn following() {
    let fake = yard_builder().stored(50).build();
    let seen = followed(yard_of(&fake).follow(FollowQuery::new().since("2026-12-03T05:00:00Z"))).await;
    assert_eq!(seen.iter().collect::<BTreeSet<_>>().len(), seen.len());
    assert_eq!(seen[0], "north-gate-V000001");
    assert_eq!(fake.open_streams(), 0);
    let people = yard_of(&yard_builder().stored(20).build()).place("weighbridge");
    let mut people = people.follow(FollowQuery::new().kind("person"));
    assert_eq!(people.next().await.unwrap().unwrap().id(), "weighbridge-P000003");
    let yard = yard_of(&yard_unit());
    let everyone = followed(yard.follow(FollowQuery::new().kind("all").since("2026-10-27"))).await;
    let vehicles = followed(yard.follow(FollowQuery::new().since("2026-10-27"))).await;
    assert!(vehicles.len() < everyone.len() && vehicles.iter().all(|id| everyone.contains(id)));
    assert_eq!(refused(yard.follow(FollowQuery::new().kind("boat")).next().await.unwrap()), invalid("kind"));
}

#[tokio::test]
async fn following_a_unit_that_starts_anew() {
    let fake = FakeUnit::new();
    fake.close_visit(make_visit(json!({"id": "weighbridge-V000001"})));
    let mut step = 0;
    fake.on_idle(move |fake| {
        step += 1;
        match step {
            1 => {
                fake.close_visit(make_visit(json!({"id": "weighbridge-V000002", "type": "car"})));
            }
            2 => {
                fake.restart(true);
                fake.close_visit(make_visit(json!({"id": "weighbridge-V000002", "type": "tractor", "rev": 2})));
                return Err(OutdoorsError::new(ErrorCode::Transport, "the unit is gone"));
            }
            _ => {}
        }
        Ok(())
    });
    let mut seen = Vec::new();
    let mut reports = yard_of(&fake).follow(());
    let ended = loop {
        match reports.next().await.unwrap() {
            Ok(report) => seen.push(format!("{} {}", report.id(), report.type_().unwrap())),
            Err(error) => break error,
        }
    };
    assert!(is_exhausted(&ended));
    assert_eq!(seen, ["weighbridge-V000002 car", "weighbridge-V000002 tractor"]);
}

#[tokio::test]
async fn events() {
    let yard = yard_of(&yard_unit());
    let events = yard.events(()).await.unwrap();
    assert_eq!(events.len(), 21);
    assert_eq!(events.describe().lines().nth(2), Some("2026-12-03 05:31:20Z weighbridge-V000017 arrived"));
    assert_eq!(events.to_value()["items"].as_array().unwrap().len(), 21);
    let last = yard.events(EventsQuery::new().visit(VISIT).limit(2)).await.unwrap();
    assert_eq!(last.iter().map(|e| e.kind.as_str()).collect::<Vec<_>>(), ["load", "left"]);
    let crossed = yard.events(EventsQuery::new().kind("crossed")).await.unwrap();
    assert_eq!(crossed.iter().map(|e| e.gate.as_deref()).collect::<Vec<_>>(), [Some("barrier"), None]);
    let at_gate = yard.place("north-gate").events(()).await.unwrap().describe();
    assert_eq!(at_gate, "2026-12-03 06:29:00Z north-gate: cameras not aligned");
    assert_eq!(yard.events("north-gate").await.unwrap().describe(), at_gate);
    assert_eq!(yard.stream("gate-a").events(EventsQuery::new().last("1h")).await.unwrap().describe(), "nothing");
    let ten = EventsQuery::new().since("2026-12-03T06:00:00Z").until("2026-12-03T06:10:00Z");
    assert_eq!(yard.events(ten).await.unwrap().len(), 2);
    assert_eq!(refused(yard.events(EventsQuery::new().limit(0)).await), invalid("limit"));
    assert_eq!(refused(yard.events(EventsQuery::new().last("soon")).await), invalid("last"));
}

#[tokio::test]
async fn counts() {
    let yard = yard_of(&yard_unit());
    let counts = yard.counts(()).await.unwrap();
    assert_eq!(
        (counts.total.arrived, counts.total.left, counts.place, counts.bucket.as_deref()),
        (16, 15, None, Some("hour"))
    );
    let days = CountsQuery::new().kind("all").bucket("day");
    assert_eq!(yard.place("north-gate").counts(days).await.unwrap().total.arrived, 2);
    let two_hours = CountsQuery::new().place("weighbridge").since("2026-12-03T05:00:00Z").until("2026-12-03T07:00:00Z");
    assert_eq!(yard.counts(two_hours).await.unwrap().buckets.len(), 2);
    let of_camera = yard.stream("cam-c").counts(CountsQuery::new().kind("all")).await.unwrap();
    assert_eq!((of_camera.place.as_deref(), of_camera.total.arrived), (Some("weighbridge"), 4));
    let wrong = error(yard.counts(CountsQuery::new().bucket("week")).await);
    assert_eq!(
        (wrong.code, wrong.status, wrong.field.as_deref()),
        (ErrorCode::InvalidParam, Some(400), Some("bucket"))
    );
    assert_eq!(refused(yard.stream("cam-c").counts(CountsQuery::new().bucket("week")).await), invalid("bucket"));
    let on_it = yard.stream("cam-a").counts(CountsQuery::new().zone("scale").min_s(100.0)).await.unwrap().total.arrived;
    assert!(0 < on_it && on_it < yard.stream("cam-a").counts(()).await.unwrap().total.arrived);
    assert_eq!(refused(yard.counts(CountsQuery::new().kind("boat")).await), invalid("kind"));
    assert_eq!(refused(yard.counts(CountsQuery::new().day("soon")).await), invalid("day"));
}

#[tokio::test]
async fn counts_of_a_stream_go_through_all_pages() {
    let fake = FakeUnit::new();
    for n in 0..250 {
        let start = format!("2026-12-03T05:{:02}:{:02}.000Z", n / 60, n % 60);
        let end = "2026-12-03T05:30:00.000Z";
        fake.add_visit(make_visit(json!({"id": format!("v{n:04}"), "start": start, "end": end})));
    }
    let counts = yard_of(&fake).stream("cam-a").counts(()).await.unwrap();
    assert_eq!((counts.total.arrived, counts.total.left), (250, 250));
    let lists = fake.requests().into_iter().filter(|seen| seen.operation == "listVisits");
    assert_eq!(lists.map(|seen| seen.params["limit"].clone()).collect::<Vec<_>>(), ["200", "200"]);
    let last = yard_of(&fake).visits(VisitsQuery::new().limit(230)).await.unwrap();
    assert_eq!((last.len(), last[0].id(), last[229].id()), (230, "v0020", "v0249"));
}

#[tokio::test]
async fn counts_of_a_stream_need_both_ends_of_the_page() {
    for page in [
        json!({"items": [], "next": null}),
        json!({"items": [], "next": null, "from": "2026-12-03T05:00:00Z"}),
        json!({"items": [], "next": null, "to": "2026-12-03T05:00:00Z"}),
    ] {
        let fake = yard_unit();
        fake.reply("listVisits", crate::client::reply(200, Body::of_bytes(page.to_string())));
        let none = error(yard_of(&fake).stream("cam-a").counts(()).await);
        assert_eq!(none.message, "stream 'cam-a' has no data yet", "{page}");
    }
}

#[tokio::test]
async fn a_picture_of_the_stream_it_is_narrowed_to() {
    let fake = yard_unit();
    assert_eq!(yard_of(&fake).stream("cam-b").picture(()).await.unwrap().source, "cam-b");
    let asked: Vec<String> = fake.requests().into_iter().map(|seen| seen.operation).collect();
    assert_eq!(asked, ["getStreamPicture"]);
}

#[tokio::test]
async fn counts_of_a_stream_without_data() {
    let none = error(yard_of(&FakeUnit::new()).stream("cam-a").counts(()).await);
    assert_eq!((none.code, none.message.as_str()), (ErrorCode::NoData, "stream 'cam-a' has no data yet"));
}

#[tokio::test]
async fn a_picture_is_of_a_stream_or_of_a_visit() {
    let fake = yard_unit();
    let yard = yard_of(&fake);
    let asked = PictureQuery::new;
    let (both, at) = ("give a stream or a visit, not both", "at is for the picture of a stream");
    let when = "when is for the picture of a visit";
    for (field, words, query) in [
        ("stream", both, asked().stream("cam-a").visit(VISIT)),
        ("stream", both, asked().stream("x").visit(VISIT).at("now").when("left")),
        ("at", at, asked().visit(VISIT).at(f64::NAN)),
        ("when", when, asked().stream("cam-a").when("best")),
        ("when", when, asked().at("now").when("worst")),
    ] {
        for yard in [&yard, &yard.stream("cam-a")] {
            let error = error(yard.picture(query.clone()).await);
            let said = (error.code, error.field.as_deref(), error.message.as_str());
            assert_eq!(said, (ErrorCode::InvalidParam, Some(field), words));
        }
    }
    assert!(fake.requests().is_empty());
}

#[tokio::test]
async fn pictures() {
    let yard = yard_of(&yard_unit());
    let picture = yard.picture(PictureQuery::new().stream("cam-a").at("2026-12-03T05:33:00Z")).await.unwrap();
    assert!(picture.jpeg.starts_with(b"\xff\xd8"));
    let size = picture.jpeg.len();
    assert_eq!(picture.describe(), format!("picture of cam-a, 2026-12-03 05:33:00Z, {size} bytes"));
    let data = json!({"source": "cam-a", "time": "2026-12-03T05:33:00.000Z", "bytes": size});
    assert_eq!(picture.to_value(), data);
    let folder = Folder::new();
    picture.save(folder.path("x.jpg")).unwrap();
    assert_eq!(std::fs::read(folder.path("x.jpg")).unwrap(), picture.jpeg);
    assert_eq!(error(picture.save(folder.path("none/x.jpg"))).code, ErrorCode::Io);
    assert_eq!(yard.stream("cam-b").picture(()).await.unwrap().source, "cam-b");
    let best = yard.picture(PictureQuery::new().visit(VISIT)).await.unwrap();
    assert_eq!(best.to_value(), json!({"source": format!("{VISIT} (best view)"), "time": null, "bytes": size}));
    for (when, words) in [("best", "best view"), ("arrived", "as it came"), ("left", "as it left")] {
        let picture = yard.picture(PictureQuery::new().visit(VISIT).when(when)).await.unwrap();
        assert_eq!(picture.source, format!("{VISIT} ({words})"));
    }
    let several = error(yard.picture(PictureQuery::new()).await);
    assert!(several.message.starts_with("there are several streams, say which one: cam-a, cam-b, "), "{several}");
    assert_eq!(refused(yard.place("nothing").picture(()).await), invalid("place"));
    let nothing = empty_unit(r#"{"schema":"om3-record-1"}"#);
    let none = error(yard_of(&nothing).picture(()).await);
    assert_eq!((none.code, none.message.as_str()), (ErrorCode::NoData, "there is no stream"));
    assert_eq!(refused(yard.picture(PictureQuery::new().visit(VISIT).when("worst")).await), invalid("when"));
    let wrong = PictureQuery::new().stream("cam-a").at(When::from(f64::NAN));
    assert_eq!(refused(yard.picture(wrong).await), invalid("at"));
}

#[tokio::test]
async fn requests_are_tried_again() {
    let fake = yard_unit();
    let yard = yard_of(&fake);
    fake.fail("getRoot", Failure::new().retry_ms(1500));
    fake.fail("getRoot", Failure::new().status(502).code("bad_gateway").message("no unit"));
    fake.disconnect("getRoot", 1);
    assert_eq!(yard.about().await.unwrap().api.as_deref(), Some("pdigger-outdoors"));
    let waits: Vec<f64> = fake.slept().iter().map(Duration::as_secs_f64).collect();
    assert!((1.5..=1.75).contains(&waits[0]) && (0.0..=0.5).contains(&waits[1]) && (0.0..=1.0).contains(&waits[2]));
    let busy = |ms| Failure::new().status(429).code("too_many_requests").retry_ms(ms);
    fake.fail("getRoot", busy(30_000));
    yard.about().await.unwrap();
    assert!((30.0..=30.25).contains(&fake.slept()[3].as_secs_f64()));
    fake.fail("getRoot", busy(30_001));
    let too_long = error(yard.about().await);
    assert_eq!((too_long.code, too_long.retry_ms, fake.slept().len()), (ErrorCode::TooManyRequests, Some(30_001), 4));
    fake.disconnect("getRoot", 4);
    assert_eq!(error(yard.about().await).to_string(), "transport: getRoot: connection refused");
    assert_eq!(fake.slept().len(), 7);
    // what can not get better is not tried again
    for status in [400, 403, 404, 500] {
        fake.fail("getRoot", Failure::new().status(status).code("x"));
        assert_eq!(error(yard.about().await).status, Some(status));
    }
    assert_eq!(fake.slept().len(), 7);
    let never = Yard::new(fake.options().retries(0)).unwrap();
    fake.fail("getRoot", Failure::new().times(2));
    assert_eq!(error(never.about().await).code, ErrorCode::NotReady);
    assert_eq!(fake.slept().len(), 7);
    never.about().await.unwrap_err();
}

#[tokio::test]
async fn waits_are_real_without_a_fake() {
    let tries = std::sync::Arc::new(AtomicUsize::new(0));
    let body = r#"{"error": {"code": "not_ready", "message": "m", "retry_ms": 20}}"#;
    let answer = move |_: &Request| {
        let status = if tries.fetch_add(1, Ordering::Relaxed) == 0 { 503 } else { 200 };
        Ok(reply(status, Body::of_bytes(body)))
    };
    let yard = Yard::new(ClientOptions::new().url("http://x").transport(Answers(answer)).random(|| 0.0)).unwrap();
    let start = Instant::now();
    yard.about().await.unwrap();
    assert!(start.elapsed() >= Duration::from_millis(20));
}

#[tokio::test]
async fn the_random_part_of_waits() {
    let waits = async |options: ClientOptions, fake: &FakeUnit| {
        fake.disconnect("getRoot", 3);
        Yard::new(options).unwrap().about().await.unwrap();
        fake.slept().split_off(fake.slept().len() - 3)
    };
    let fake = FakeUnit::new();
    let seeded = waits(fake.options().seed(5), &fake).await;
    assert_eq!(waits(fake.options().seed(5), &fake).await, seeded);
    assert_ne!(waits(fake.options().seed(6), &fake).await, seeded);
    let of = |random: f64| fake.options().random(move || random);
    assert_eq!(waits(of(0.0), &fake).await, [Duration::ZERO; 3]);
    let most = [250, 500, 1000].map(Duration::from_millis);
    assert_eq!(waits(of(1.0), &fake).await, most);
    assert_eq!(waits(of(7.0), &fake).await, most);
    // without a seed it is another one every time
    #[derive(Clone)]
    struct Unseeded(FakeUnit);
    impl Transport for Unseeded {
        fn send(
            &self,
            request: Request,
        ) -> futures::future::BoxFuture<'static, pdigger_outdoors_sdk::Result<pdigger_outdoors_sdk::transport::Response>>
        {
            self.0.send(request)
        }
    }
    let unseeded = || {
        let sleeper = fake.clone();
        let clock = move |wait: Duration| {
            let _ = sleeper.options();
            NOTED.with_borrow_mut(|noted| noted.push(wait));
            std::future::ready(())
        };
        ClientOptions::new().url("http://x").transport(Unseeded(fake.clone())).sleep(clock)
    };
    for _ in 0..2 {
        fake.disconnect("getRoot", 1);
        Yard::new(unseeded()).unwrap().about().await.unwrap();
    }
    let noted = NOTED.take();
    assert_ne!(noted[0], noted[1]);
}

thread_local! {
    static NOTED: std::cell::RefCell<Vec<Duration>> = const { std::cell::RefCell::new(Vec::new()) };
}

#[tokio::test]
async fn code_that_makes_its_own_yard() {
    let fake = FakeUnit::new();
    fake.close_visit(make_visit(json!({"type": "car"})));
    fake.publish("event", make_event("stopped", json!({})));
    fake.fail("getRoot", ());
    let _using = use_fake(&fake);
    let yard = Yard::new(()).unwrap();
    assert_eq!(yard.about().await.unwrap().unit_id.as_deref(), Some("yard-unit"));
    assert_eq!(yard.visits(()).await.unwrap()[0].type_(), Some("car"));
    let replay = Replay::open_async("http://outdoors-orin.local:8130/api/v3/export").await.unwrap();
    assert_eq!(replay.visits(()).unwrap().len(), 1);
    assert_eq!(fake.slept().len(), 1);
}

#[tokio::test]
async fn a_stream_without_a_place() {
    let fake = empty_unit(r#"{"schema":"om3-record-1","streams":[{"id":"x"}],"places":[{"id":"p"}]}"#);
    assert_eq!(yard_of(&fake).stream("x").now(()).await.unwrap().place, "p");
}

#[tokio::test]
async fn the_only_stream_need_not_be_named() {
    let fake = empty_unit(r#"{"schema":"om3-record-1","streams":[{"id":"x"}]}"#);
    fake.publish("event", make_event("stopped", json!({"stream": "x"})));
    assert_eq!(yard_of(&fake).picture(()).await.unwrap().source, "x");
}

// ---- without async --------------------------------------------------------------------------------------------------
#[test]
fn the_same_calls_without_async() {
    let fake = yard_builder().stored(60).build();
    let yard = blocking::Yard::new(fake.options()).unwrap();
    assert_eq!((yard.url(), format!("{yard:?}")), ("http://fake", "blocking::Yard(http://fake)".to_owned()));
    assert_eq!(yard.about().unwrap().unit_id.as_deref(), Some("yard-unit"));
    assert_eq!((yard.places().unwrap().len(), yard.streams().unwrap().len()), (3, 6));
    assert_eq!(yard.alignment("weighbridge").unwrap().state, "aligned");
    assert_eq!(yard.now("weighbridge").unwrap().place, "weighbridge");
    assert_eq!(yard.at("2026-12-03T05:33:00Z", "weighbridge").unwrap().vehicles, 1);
    assert_eq!(yard.visit(VISIT).unwrap().id(), VISIT);
    assert_eq!(yard.events(EventsQuery::new().visit(VISIT).limit(1)).unwrap()[0].kind, "left");
    assert!(yard.counts(()).unwrap().total.arrived > 10);
    assert!(!yard.picture("cam-a").unwrap().jpeg.is_empty());
    let folder = Folder::new();
    let saved = yard.save(folder.path("x.ndjson"), SaveQuery::new().place("weighbridge")).unwrap();
    assert!(saved.messages > 20);
    assert_eq!(yard.stream("cam-c").visits(()).unwrap().len(), 3);
    // what goes on is an iterator
    let mut nows = yard.place("weighbridge").watch(());
    assert_eq!(format!("{nows:?}"), "Items");
    assert_eq!(nows.next().unwrap().unwrap().place, "weighbridge");
    assert_eq!(fake.open_streams(), 1);
    drop(nows);
    assert_eq!(fake.open_streams(), 0);
    let mut seen = Vec::new();
    for report in yard.follow(FollowQuery::new().since("-1h")) {
        match report {
            Ok(report) => seen.push(report.id().to_owned()),
            Err(error) => assert!(is_exhausted(&error), "{error}"),
        }
    }
    assert!(seen.len() > 5);
    let same = yard.clone();
    yard.close();
    assert_eq!(error(same.about()).code, ErrorCode::StreamClosed);
    assert_eq!(refused(blocking::Yard::new("ftp://unit")), invalid("url"));
}
