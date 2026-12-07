//! What a recording says where a rule begins or ends: the last moment, equal versions, the longest list.

use std::time::Duration;

use pdigger_outdoors_sdk::testing::{make_event, make_visit};
use pdigger_outdoors_sdk::{
    CountsQuery, DateTime, ErrorCode, EventsQuery, OutdoorsError, Replay, VisitReport, Visits, VisitsQuery,
};
use serde_json::{Value, json};

use crate::support::{invalid, refused, yard_file};

/// A visit that has closed.
fn closed(visit: Value) -> (&'static str, Value) {
    ("visit", json!({"change": "closed", "visit": visit}))
}

fn ids(visits: Result<Visits, OutdoorsError>) -> String {
    visits.unwrap().iter().map(VisitReport::id).collect()
}

/// A recording of these messages.
fn replay_of<const N: usize>(messages: [(&str, Value); N]) -> Replay {
    replay_with(json!({}), messages)
}

/// The same with more in its header.
fn replay_with<const N: usize>(header: Value, messages: [(&str, Value); N]) -> Replay {
    let mut first = json!({"schema": "om3-record-1", "places": [{"id": "weighbridge"}]});
    first.as_object_mut().unwrap().extend(header.as_object().unwrap().clone());
    let mut lines = vec![first];
    let row = |(n, (kind, data)): (usize, (&str, Value))| json!({"id": n + 1, "kind": kind, "data": data});
    lines.extend(messages.into_iter().enumerate().map(row));
    Replay::of_lines(lines.iter().map(Value::to_string)).unwrap()
}

/// The highest `rev` counts, and of equal ones the later; a report is of the first closing.
#[test]
fn versions_of_a_visit() {
    let version = |rev: i64, type_: &str| {
        let visit = make_visit(json!({"id": "v", "rev": rev, "type": type_}));
        ("visit", json!({"change": "closed", "visit": visit}))
    };
    let replay = replay_of([version(3, "semi_trailer"), version(3, "car"), version(2, "tractor")]);
    assert_eq!(replay.visit("v").unwrap().type_(), Some("car"));
    let reports: Vec<VisitReport> = replay.follow(()).map(Result::unwrap).collect();
    assert_eq!(reports.iter().map(VisitReport::type_).collect::<Vec<_>>(), [Some("semi_trailer")]);
}

#[test]
fn events_come_by_time_then_id() {
    let event = |id: &str, minute: u8| {
        ("event", make_event("stopped", json!({"id": id, "time": format!("2026-12-03T05:0{minute}:00Z")})))
    };
    let replay = replay_of([event("c", 2), event("a", 2), event("b", 2), event("z", 1)]);
    let ids = replay.events(()).unwrap().iter().map(|e| e.id.clone().unwrap()).collect::<String>();
    assert_eq!(ids, "zabc");
}

/// What a `now` message says holds for five seconds; the data of a place ends five seconds after its newest.
#[test]
fn a_moment_of_a_place() {
    let objects = json!([{"id": "o", "kind": "vehicle"}]);
    let now = json!({"place": "weighbridge", "time": "2026-12-03T05:00:00Z", "objects": objects, "vehicles": 1});
    let replay = replay_of([("now", now), ("event", make_event("stopped", json!({"time": "2026-12-03T05:10:00Z"})))]);
    let vehicles = |time: &str| replay.at(format!("2026-12-03T05:{time}Z"), "weighbridge").map(|now| now.vehicles);
    assert_eq!((vehicles("00:05.000").unwrap(), vehicles("00:05.001").unwrap()), (1, 0));
    assert_eq!(vehicles("10:05.000").unwrap(), 0);
    assert_eq!(refused(vehicles("10:05.001")).0, ErrorCode::NoData);
}

#[test]
fn a_moment_is_a_stretch_of_time() {
    let replay = replay_of([("visit", json!({"visit": make_visit(json!({"id": "v"}))}))]);
    let asked = |time: &str| VisitsQuery::new().since(time).until(time);
    let found = |time: &str| replay.visits(asked(time)).unwrap().len();
    assert_eq!((found("2026-12-03T05:32:00Z"), found("2026-12-03T05:30:00Z")), (1, 0));
}

#[test]
fn at_most_a_thousand_buckets() {
    let replay = replay_of([("visit", json!({"visit": make_visit(json!({}))}))]);
    let start = DateTime::parse("2026-10-01T00:00:00Z").unwrap();
    let buckets = |ms: u64| replay.counts(CountsQuery::new().since(start).until(start + Duration::from_millis(ms)));
    let hours = buckets(3_600_000_000).unwrap();
    assert_eq!((hours.bucket.as_deref(), hours.buckets.len()), (Some("hour"), 1000));
    // hours would be too many
    let longer = || CountsQuery::new().since(start).until(start + Duration::from_millis(3_600_000_001));
    let days = replay.counts(longer()).unwrap();
    assert_eq!((days.bucket.as_deref(), days.buckets.len()), (Some("day"), 42));
    assert_eq!(days.to_value(), replay.counts(longer().bucket("day")).unwrap().to_value());
    let words = "more than 1000 buckets: ask for a shorter time";
    for (asked, said) in [
        (longer().bucket("hour"), format!("{words} or bucket=day")),
        (longer().since("2020-01-01").bucket("day"), words.to_owned()),
    ] {
        let error = replay.counts(asked).unwrap_err();
        assert_eq!(
            (error.code, error.field.as_deref(), &error.message),
            (ErrorCode::InvalidParam, Some("bucket"), &said)
        );
    }
}

/// What is not given is the data's first or newest time, or the other end where all the data is beyond that.
#[test]
fn counts_of_a_time_without_data() {
    let replay = replay_of([("visit", json!({"visit": make_visit(json!({}))}))]);
    for (asked, at) in [
        (CountsQuery::new().until("2020-01-01T10:00:00Z"), "2020-01-01T10:00:00Z"),
        (CountsQuery::new().since("2030-01-01"), "2030-01-01T00:00:00Z"),
    ] {
        let (counts, at) = (replay.counts(asked).unwrap(), DateTime::parse(at));
        assert_eq!((counts.start, counts.end, counts.buckets.len()), (at, at, 1));
        assert_eq!((counts.total.arrived, counts.total.left), (0, 0));
    }
}

/// A version without a number is the oldest.
#[test]
fn a_version_without_a_number() {
    let replay = replay_of([
        closed(make_visit(json!({"rev": 1, "type": "car"}))),
        closed(make_visit(json!({"rev": null, "type": "utv"}))),
    ]);
    let types: Vec<Option<String>> = replay.visits(()).unwrap().iter().map(|v| v.type_().map(str::to_owned)).collect();
    assert_eq!(types, [Some("car".to_owned())]);
}

#[test]
fn events_without_an_id_come_first() {
    let event = |id: Value| ("event", make_event("stopped", json!({"id": id})));
    let replay = replay_of([event("b".into()), event(Value::Null), event("a".into())]);
    let ids: Vec<Option<String>> = replay.events(()).unwrap().iter().map(|e| e.id.clone()).collect();
    assert_eq!(ids, [None, Some("a".to_owned()), Some("b".to_owned())]);
}

#[test]
fn counts_of_a_place_that_is_not_there() {
    let asked = CountsQuery::new().place("nowhere").since("2026-12-03T05:00:00Z").until("2026-12-03T06:00:00Z");
    let wrong = (ErrorCode::InvalidParam, Some("place".to_owned()));
    assert_eq!(refused(Replay::open(yard_file()).unwrap().counts(asked)), wrong);
}

#[test]
fn counts_from_or_to_a_moment() {
    let replay = Replay::open(yard_file()).unwrap();
    let moment = DateTime::parse("2026-12-03T05:00:00Z").unwrap();
    let days = CountsQuery::new().bucket("day");
    let whole = replay.counts(days.clone()).unwrap();
    let later = replay.counts(days.clone().since(moment)).unwrap();
    let earlier = replay.counts(days.until(moment)).unwrap();
    assert_eq!((later.start, later.end), (Some(moment), whole.end));
    assert_eq!((earlier.start, earlier.end), (whole.start, Some(moment)));
}

#[test]
fn days_share_nothing() {
    let (last, first) = ("2026-12-02T23:59:59.999Z", "2026-12-03T00:00:00.000Z");
    let visit = |id: &str, t: &str| closed(make_visit(json!({"id": id, "start": t, "end": t})));
    let event = |id: &str, t: &str| ("event", make_event("stopped", json!({"id": id, "time": t})));
    let replay = replay_of([visit("a", last), visit("b", first), event("a", last), event("b", first)]);
    for (day, id) in [("2026-12-02", "a"), ("2026-12-03", "b")] {
        assert_eq!(ids(replay.visits(VisitsQuery::new().day(day))), id);
        let events = replay.events(EventsQuery::new().day(day)).unwrap();
        assert_eq!(events.iter().map(|e| e.id.as_deref()).collect::<Vec<_>>(), [Some(id)]);
    }
}

#[test]
fn a_visit_without_a_length() {
    // it is shorter than any other
    let lengthless = make_visit(json!({"id": "a", "duration_s": null, "end": null}));
    let replay = replay_of([closed(lengthless), closed(make_visit(json!({"id": "b", "duration_s": 9})))]);
    assert_eq!(ids(replay.visits(VisitsQuery::new().min_s(9.0))), "b");
    assert_eq!(ids(replay.visits(VisitsQuery::new().min_s(0.0))), "ab");
    // and was last seen when it came
    let start = "2026-12-03T05:00:00.000Z";
    let visit = make_visit(json!({"start": start, "end": null, "duration_s": null}));
    let data = replay_of([("visit", json!({"change": "opened", "visit": visit}))]).to_value();
    assert_eq!((&data["start"], &data["end"]), (&json!(start), &json!(start)));
}

#[test]
fn a_stream_has_its_own_first_and_newest_data() {
    let visit = |id: &str, stream: &str, start: &str, end: &str| {
        let time = |t: &str| format!("2026-12-03T{t}:00Z");
        closed(make_visit(json!({"id": id, "cameras": [stream], "start": time(start), "end": time(end)})))
    };
    let late = make_event("crossed", json!({"id": "late", "stream": "cam-b", "time": "2026-12-03T07:00:00Z"}));
    let replay =
        replay_of([visit("a", "cam-a", "05:00", "05:10"), visit("b", "cam-b", "04:00", "06:00"), ("event", late)]);
    let of_a = replay.stream("cam-a").unwrap();
    assert_eq!(ids(of_a.visits(VisitsQuery::new().last("1m"))), "a");
    assert_eq!(ids(of_a.visits(VisitsQuery::new().since("+00:10:00"))), "a");
    assert_eq!(ids(of_a.visits(VisitsQuery::new().since("+00:10:00.001"))), "");
    let events = replay.events(EventsQuery::new().last("1m")).unwrap();
    assert_eq!(events.iter().map(|e| e.id.as_deref()).collect::<Vec<_>>(), [Some("late")]);
    // only a stream has a beginning
    assert_eq!(refused(replay.visits(VisitsQuery::new().since("+00:10:00"))), invalid("from"));
}

#[test]
fn nobody_is_still_there_when_nothing_is_known_of_the_place() {
    let opened = |place: &str| {
        let start = "2026-12-03T05:00:00Z";
        let visit = make_visit(json!({"id": place, "place": place, "start": start, "end": null, "duration_s": 60.0}));
        ("visit", json!({"change": "opened", "visit": visit}))
    };
    let streams =
        json!([{"id": "a", "place": "played", "kind": "recording"}, {"id": "b", "place": "seen", "kind": "camera"}]);
    let late = make_event("stopped", json!({"place": "elsewhere", "time": "2026-12-03T06:00:00Z", "visit": null}));
    let replay = replay_with(json!({"streams": streams}), [opened("played"), opened("seen"), ("event", late)]);
    for (since, there) in [
        ("2026-12-03T05:01:00Z", "playedseen"),
        ("2026-12-03T05:01:00.001Z", "seen"),
        ("2026-12-03T06:00:00Z", "seen"),
        ("2026-12-03T06:00:00.001Z", ""),
    ] {
        assert_eq!(ids(replay.visits(VisitsQuery::new().since(since))), there, "{since}");
    }
    assert_eq!(ids(replay.visits(VisitsQuery::new().until("2026-12-03T07:00:00Z"))), "playedseen");
}

#[test]
fn a_saved_stretch_of_time() {
    let replay = |header: Value| {
        let (start, end) = ("2026-12-03T05:00:00Z", "2026-12-03T05:10:00Z");
        let gone = closed(make_visit(json!({"id": "a", "start": start, "end": end})));
        let start = "2026-12-03T05:05:00Z";
        let open = make_visit(json!({"id": "b", "start": start, "end": null, "duration_s": 600.0}));
        replay_with(header, [gone, ("visit", json!({"visit": open}))])
    };
    let times = |replay: &Replay| {
        let data = replay.to_value();
        (data["start"].clone(), data["end"].clone())
    };
    let since = replay(json!({"from": "2026-12-03T05:04:00Z"}));
    assert_eq!(times(&since), (json!("2026-12-03T05:04:00.000Z"), json!("2026-12-03T05:15:00.000Z")));
    // without a "to" as of any recording
    assert_eq!(since.at("2026-12-03T05:15:05Z", ()).unwrap().vehicles, 1);
    let until = replay(json!({"to": "2026-12-03T05:06:00Z"}));
    assert_eq!(times(&until), (json!("2026-12-03T05:00:00.000Z"), json!("2026-12-03T05:06:00.000Z")));
    assert_eq!(ids(until.visits(VisitsQuery::new().since("now"))), "ab");
    assert_eq!(ids(until.visits(VisitsQuery::new().since("2026-12-03T05:06:00.001Z"))), "a");
    assert_eq!(refused(until.at("2026-12-03T05:06:00.001Z", ())).0, ErrorCode::NoData);
    let past = replay(json!({"from": "2026-12-03T08:00:00Z", "to": "2026-12-03T09:00:00Z"}));
    assert_eq!(times(&past), (Value::Null, Value::Null));
    assert_eq!(ids(past.visits(())), "ab");
    assert_eq!(ids(past.visits(VisitsQuery::new().since("2026-12-03T05:00:00Z"))), "a");
    let error = past.now(()).unwrap_err();
    assert_eq!((error.code, error.message.as_str()), (ErrorCode::NoData, "place 'weighbridge' has no data"));
}

/// Of the cameras that no longer see it, the last one tells when.
#[test]
fn when_a_visit_was_last_seen_at_a_past_moment() {
    let mut visit = make_visit(json!({"start": "2026-12-03T05:00:00Z", "end": "2026-12-03T05:10:00Z"}));
    let time = |t: &str| json!(format!("2026-12-03T{t}:00Z"));
    visit["cameras"] = json!([
        {"stream": "cam-0", "start": time("05:01"), "end": time("05:02")},
        {"stream": "cam-1", "start": time("05:03"), "end": time("05:04")},
        {"stream": "cam-2", "start": time("05:06"), "end": null},
    ]);
    let replay = replay_of([closed(visit)]);
    for (moment, seen) in [("05:00:30", "05:00:00"), ("05:02:30", "05:02:00"), ("05:05:00", "05:04:00")] {
        let now = replay.at(format!("2026-12-03T{moment}Z"), ()).unwrap();
        let seen_then: Vec<String> = now.objects.iter().map(|o| o.seen.unwrap().to_string()).collect();
        assert_eq!(seen_then, [format!("2026-12-03T{seen}.000Z")], "{moment}");
    }
}

#[test]
fn nothing_to_tell_of() {
    let header = json!({
        "schema": "om3-record-1", "streams": [{"id": "s"}],
        "places": [{"id": "p", "alignment": {"state": "single"}}, {"id": "q"}],
    });
    let empty = Replay::of_lines([header.to_string()]).unwrap();
    let no_data = |error: OutdoorsError| {
        assert_eq!(error.code, ErrorCode::NoData, "{error}");
        (error.message, error.status)
    };
    let gone = |message: &str| (message.to_owned(), Some(404));
    assert_eq!(no_data(empty.now("p").unwrap_err()), gone("place 'p' has no data"));
    assert_eq!(no_data(empty.counts(()).unwrap_err()), gone("there is no data"));
    assert_eq!(no_data(empty.counts("p").unwrap_err()), gone("place 'p' has no data"));
    assert_eq!(no_data(empty.stream("s").unwrap().counts(()).unwrap_err()), gone("stream 's' has no data"));
    assert_eq!(no_data(empty.alignment("q").unwrap_err()), gone("place 'q' has no alignment"));
    for (message, status) in
        [no_data(empty.at("now", "p").unwrap_err()), no_data(empty.visits(VisitsQuery::new().last("1h")).unwrap_err())]
    {
        assert!(message.contains("no data") && status.is_none(), "{message}");
    }
    assert_eq!(no_data(empty.picture(()).unwrap_err()).1, None);
    assert_eq!(empty.alignment("p").unwrap().state, "single");
    assert_eq!(empty.events(()).unwrap().describe(), "nothing");
    assert_eq!(empty.follow(()).count(), 0);
}

#[test]
fn places_that_only_the_messages_name() {
    let visit = make_visit(json!({"place": "yard", "cameras": ["cam-a", "cam-b"]}));
    let replay = Replay::of_lines([json!({"kind": "visit", "data": {"visit": visit}}).to_string()]).unwrap();
    let place = json!({"id": "yard", "name": "yard", "streams": ["cam-a", "cam-b"], "live": false});
    assert_eq!(replay.places().unwrap().to_value(), json!({"items": [place]}));
    let stream = |id: &str| json!({"id": id, "name": id, "place": "yard", "kind": "recording", "state": "stored"});
    assert_eq!(replay.streams().unwrap().to_value(), json!({"items": [stream("cam-a"), stream("cam-b")]}));
}

#[test]
fn a_recording_of_one() {
    let header = json!({"schema": "om3-record-1", "places": [{"id": "weighbridge"}], "streams": [{"id": "cam-a"}]});
    let visit = json!({"kind": "visit", "data": closed(make_visit(json!({}))).1});
    let replay = Replay::of_lines([header, visit].map(|line| line.to_string())).unwrap();
    let time = "2026-12-03 05:31:20Z to 05:34:02Z";
    assert_eq!(replay.describe(), format!("recording: 1 place, 1 stream, 1 message, 1 visit, {time}"));
}

/// As the message said, but not live, at the time that was asked for, and without what is no object.
#[test]
fn a_stored_moment() {
    let mut now = json!({
        "place": "weighbridge", "time": "2026-12-03T05:00:00Z", "live": true, "age_s": 0.5, "more": 1,
        "objects": [{"id": "o", "kind": "vehicle"}, 5], "vehicles": 1, "people": 0,
    });
    let then = replay_of([("now", now.clone())]).at("2026-12-03T05:00:01Z", "weighbridge").unwrap();
    now["time"] = "2026-12-03T05:00:01.000Z".into();
    now["objects"].as_array_mut().unwrap().pop();
    (now["live"], now["age_s"]) = (false.into(), Value::Null);
    assert_eq!(then.to_value(), now);
}

/// The alignment a place had at that time, from the very moment it was told.
#[test]
fn the_alignment_of_a_moment() {
    let visit = json!({"kind": "visit", "data": closed(make_visit(json!({}))).1});
    let weak = json!({"place": "weighbridge", "state": "weak", "text": "few views"});
    let weak = json!({"time": "2026-12-03T05:32:00Z", "kind": "alignment", "data": weak});
    let header = json!({"schema": "om3-record-1", "places": [{"id": "weighbridge"}]});
    let replay = Replay::of_lines([header, visit, weak].map(|line| line.to_string())).unwrap();
    let alignment = |time: &str| replay.at(format!("2026-12-03T{time}Z"), ()).unwrap().to_value()["alignment"].clone();
    assert_eq!(alignment("05:32:00.000"), json!({"state": "weak", "text": "few views"}));
    assert_eq!(alignment("05:31:59.999"), Value::Null);
}

#[test]
fn a_stream_sees_an_object_or_has_a_track_of_it() {
    let objects = json!([
        {"id": "a", "cameras": ["cam-a"]}, {"id": "b", "tracks": {"cam-a": "7"}},
        {"id": "c", "cameras": ["cam-b"], "tracks": {"cam-b": "1"}},
    ]);
    let streams = json!([{"id": "cam-a", "place": "p"}]);
    let header = json!({"schema": "om3-record-1", "places": [{"id": "p"}], "streams": streams});
    let now = json!({"place": "p", "time": "2026-12-03T05:00:00Z", "objects": objects});
    let lines = [header, json!({"kind": "now", "data": now})];
    let replay = Replay::of_lines(lines.map(|line| line.to_string())).unwrap().stream("cam-a").unwrap();
    let seen = replay.now(()).unwrap().objects;
    assert_eq!(seen.iter().map(|o| o.id.as_str()).collect::<Vec<_>>(), ["a", "b"]);
}
