//! The small vectors: numbers, words, times, and what models say of themselves.

use std::collections::BTreeMap;

use pdigger_outdoors_sdk::testing::{make_event, make_visit};
use pdigger_outdoors_sdk::text::{
    cargo_words, clock, count, day_time, duration, fmt, join_and, kind_words, load_words, noun, percent, plural,
    ranked, span, trailer_load_words, trailer_words, whole, words,
};
use pdigger_outdoors_sdk::times::{resolve, window};
use pdigger_outdoors_sdk::{
    Alignment, Cargo, Counts, DateTime, ErrorCode, Event, Load, Now, OutdoorsError, Place, Root, Stream, Visit,
    VisitReport, When, summarize,
};
use serde_json::{Value, json};

use crate::support::{items, load};

fn number(value: &Value) -> f64 {
    value.as_f64().unwrap()
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap()
}

fn time(value: &Value) -> DateTime {
    DateTime::parse(text(value)).unwrap()
}

#[test]
fn numbers() {
    let vectors = load("vectors/numbers.json");
    for case in items(&vectors["fmt"]) {
        assert_eq!(fmt(number(&case[0]), number(&case[1]) as usize), text(&case[2]), "{case}");
        if case[1] == 0 {
            assert_eq!(whole(number(&case[0])), text(&case[2]));
        }
    }
    // what is no number, and decimals that a double cannot hold, give no panic
    assert_eq!([fmt(f64::NAN, 5), fmt(f64::INFINITY, 2), fmt(f64::NEG_INFINITY, 0)], ["NaN", "inf", "-inf"]);
    let most = fmt(1.0, usize::MAX);
    assert_eq!((most.len(), &most[..4]), (310, "1.00"));
    assert_eq!(fmt(2.0, 308), "2");
    for case in items(&vectors["percent"]) {
        assert_eq!(percent(number(&case[0])), text(&case[1]), "{case}");
    }
    for case in items(&vectors["duration"]) {
        assert_eq!(duration(number(&case[0])), text(&case[1]), "{case}");
    }
    for case in items(&vectors["count"]) {
        assert_eq!(count(case[0].as_i64().unwrap(), "vehicle", "vehicles"), text(&case[1]), "{case}");
    }
}

#[test]
fn the_words() {
    let vectors = load("vectors/words.json");
    for case in items(&vectors["load"]) {
        let load = case[0].is_object().then(|| Load::from_value(&case[0]).unwrap());
        assert_eq!(load_words(load.as_ref()).as_deref(), case[1].as_str(), "{case}");
    }
    for case in items(&vectors["cargo"]) {
        let cargo = case[0].is_object().then(|| Cargo::from_value(&case[0]).unwrap());
        assert_eq!(cargo_words(cargo.as_ref()).as_deref(), case[1].as_str(), "{case}");
    }
    for case in items(&vectors["noun"]) {
        assert_eq!(noun(case[0].as_str(), case[1].as_str()), text(&case[2]), "{case}");
    }
    for case in items(&vectors["plural"]) {
        assert_eq!(plural(text(&case[0])), text(&case[1]), "{case}");
    }
    for case in items(&vectors["kind"]) {
        assert_eq!(kind_words(case[0].as_str()), text(&case[1]), "{case}");
    }
    for case in items(&vectors["join"]) {
        let names: Vec<&str> = items(&case[0]).iter().map(text).collect();
        assert_eq!(join_and(&names), text(&case[1]), "{case}");
    }
    for case in items(&vectors["ranked"]) {
        let counts: BTreeMap<String, i64> =
            case[0].as_object().unwrap().iter().map(|(key, n)| (key.clone(), n.as_i64().unwrap())).collect();
        assert_eq!(json!(ranked(&counts)), case[1], "{case}");
    }
    assert_eq!(join_and::<&str>(&[]), "");
    assert_eq!(words("not_identifiable"), "not identifiable");
}

/// What a vector says about a text or an error.
fn outcome(result: Result<String, OutdoorsError>) -> Value {
    result.map_or_else(|error| json!({"error": error.code.as_str(), "field": error.field}), Value::from)
}

#[test]
fn times() {
    let vectors = load("vectors/times.json");
    for case in items(&vectors["parse"]) {
        let parsed = DateTime::parse(text(&case[0]));
        assert_eq!(parsed.map(|t| t.to_string()).as_deref(), case[1].as_str(), "{case}");
    }
    for case in items(&vectors["day_time"]) {
        assert_eq!(day_time(time(&case[0])), text(&case[1]), "{case}");
    }
    for case in items(&vectors["clock"]) {
        assert_eq!(clock(time(&case[0]), time(&case[1])), text(&case[2]), "{case}");
    }
    for case in items(&vectors["span"]) {
        assert_eq!(span(time(&case[0]), time(&case[1])), text(&case[2]), "{case}");
    }
    for case in items(&vectors["window"]) {
        let args = &case["args"];
        let when = |key: &str| match &args[key] {
            Value::Null => None,
            Value::String(text) => Some(When::from(text.as_str())),
            number => Some(When::from(number.as_f64().unwrap())),
        };
        let (last, day) = (args["last"].as_str(), args["day"].as_str());
        let made = match window(when("since").as_ref(), when("until").as_ref(), last, day) {
            Ok((from, to)) => json!([from, to]),
            Err(error) => json!({"error": error.code.as_str(), "field": error.field}),
        };
        assert_eq!(made, case["result"], "{case}");
    }
    for case in items(&vectors["param"]) {
        let when = match &case[0] {
            Value::String(text) => When::from(text.as_str()),
            number => When::from(number.as_f64().unwrap()),
        };
        assert_eq!(outcome(when.param("from")), case[1], "{case}");
    }
    for case in items(&vectors["resolve"]) {
        let at = |key: &str| case[key].as_str().and_then(DateTime::parse);
        let made = resolve(text(&case["text"]), text(&case["role"]), at("newest"), at("start"));
        assert_eq!(outcome(made.map(|t| t.to_string())), case["result"], "{case}");
    }
    for case in items(&vectors["resolve_without_data"]) {
        let made = resolve(text(&case[0]), "from", None, None);
        assert_eq!(outcome(made.map(|t| t.to_string())), case[1], "{case}");
    }
}

/// The models of `describe.json` by their names there.
fn describe(model: &str, data: &Value) -> String {
    let said = match model {
        "visit" => Visit::from_value(data).map(|v| VisitReport::new(v, names()).describe()),
        "alignment" => Alignment::from_value(data).map(|a| a.describe()),
        "now" => Now::from_value(data).map(|n| n.describe()),
        "root" => Root::from_value(data).map(|r| r.describe()),
        "event" => Event::from_value(data).map(|e| e.describe()),
        "counts" => Counts::from_value(data).map(|c| c.describe()),
        "stream" => Stream::from_value(data).map(|s| s.describe()),
        "place" => Place::from_value(data).map(|p| p.describe()),
        _ => panic!("{model}"),
    };
    said.unwrap()
}

/// No names: what the vectors are made with.
fn names() -> pdigger_outdoors_sdk::Names {
    pdigger_outdoors_sdk::Names::default()
}

#[test]
fn what_models_say() {
    let vectors = load("vectors/describe.json");
    for case in items(&vectors) {
        assert_eq!(describe(text(&case[0]), &case[1]), text(&case[2]), "{case}");
    }
}

/// When a stop in a zone began and ended, the same of the stays in that zone, and whether the whole vehicle stood in it.
type Standing = ((&'static str, &'static str), &'static [(&'static str, &'static str, bool)], Option<bool>);

#[test]
fn a_stay_or_a_stop_without_an_end_goes_on() {
    let cases: [Standing; 8] = [
        (("05:10", ""), &[("05:00", "05:30", false), ("05:40", "", true)], Some(true)),
        (("05:10", ""), &[("05:00", "", true), ("05:20", "05:50", false)], Some(true)),
        (("05:10", ""), &[("05:00", "05:30", true), ("05:40", "05:59", false)], Some(true)),
        (("05:10", ""), &[("05:00", "05:10", true)], Some(true)),
        (("05:10", ""), &[("05:00", "05:09", true)], None),
        (("05:10", "05:30"), &[("05:00", "05:15", false), ("05:20", "", true)], Some(true)),
        (("05:10", "05:30"), &[("05:00", "05:21", false), ("05:20", "", true)], Some(false)),
        (("05:10", "05:30"), &[("05:00", "05:20", false), ("05:20", "", true)], Some(false)),
    ];
    let time = |at: &str| if at.is_empty() { Value::Null } else { json!(format!("2026-12-03T{at}Z")) };
    let part = |start: &str, end: &str| json!({"zone": "z", "start": time(start), "end": time(end)});
    for ((start, end), stays, whole) in cases {
        let stay = |(start, end, whole): &(&str, &str, bool)| {
            let mut stay = part(start, end);
            stay["whole"] = json!(whole);
            stay
        };
        let visit = json!({
            "id": "v", "state": "open", "start": "2026-12-03T05:00:00Z",
            "stops": [part(start, end)], "zones": stays.iter().map(stay).collect::<Vec<_>>(),
        });
        let report = VisitReport::new(Visit::from_value(&visit).unwrap(), names());
        assert_eq!(report.to_value()["stops"][0]["whole"], json!(whole), "{visit}");
    }
}

#[test]
fn three_crossings_are_told() {
    for (count, last) in [(3, "  crossed barrier at 05:00:03Z"), (4, "  and 1 more crossing")] {
        let gate = |second| json!({"gate": "barrier", "time": format!("2026-12-03T05:00:0{second}Z")});
        let gates: Vec<Value> = (1..=count).map(gate).collect();
        let visit = json!({"id": "v", "state": "closed", "start": "2026-12-03T05:00:00Z", "gates": gates});
        let report = VisitReport::new(Visit::from_value(&visit).unwrap(), names());
        assert_eq!(report.describe().lines().rfind(|line| line.contains("cross")), Some(last));
    }
}

#[test]
fn an_alignment_is_of_the_place() {
    let event = make_event("aligned", json!({"visit": null, "stream": "cam-b", "place": "weighbridge"}));
    assert_eq!(describe("event", &event), "2026-12-03 05:32:00Z weighbridge: cameras aligned");
}

/// Only that, whatever else it carries.
#[test]
fn an_event_says_what_its_kind_is_about() {
    let data = json!({
        "seen": true, "duration_s": 65.0, "stopped_s": 70.0, "direction": "a_to_b", "type": "van",
        "load": {"state": "loaded", "band": [5, 10], "sure": 0.4}, "load_change": "none",
        "cargo": {"kind": "stone_trays", "count": 3}, "state": "weak", "reason": "timeout",
    });
    for (kind, says) in [
        ("arrived", "v arrived"),
        ("left", "v left after 1 min 5 s"),
        ("moving", "v moved off from z after 1 min 10 s"),
        ("stopped", "v stopped on z"),
        ("reversing", "v is reversing"),
        ("entered", "v entered z"),
        ("exited", "v left z after 1 min 5 s"),
        ("crossed", "v crossed g (a to b)"),
        ("load", "v: load 5-10 % full (40 % sure)"),
        ("type", "v is a van"),
        ("cargo", "v carries stone trays, 3"),
        ("stream_up", "stream s started (timeout)"),
        ("stream_down", "stream s stopped (timeout)"),
        ("aligned", "p: cameras only roughly aligned"),
        ("alignment_weak", "p: cameras only roughly aligned"),
        ("other_kind", "v: other kind"),
    ] {
        let event = json!({
            "time": "2026-12-03T05:32:00Z", "kind": kind, "place": "p", "visit": "v", "zone": "z", "gate": "g",
            "stream": "s", "data": data,
        });
        assert_eq!(describe("event", &event), format!("2026-12-03 05:32:00Z {says}"));
    }
}

#[test]
fn the_load_of_each_trailer() {
    type Trailer<'a> = (&'a str, Option<&'a str>, Option<[f64; 2]>);
    let trailers = |rows: &[Trailer]| {
        let rows: Vec<Value> = rows
            .iter()
            .map(|(position, state, band)| json!({"position": position, "state": state, "band": band}))
            .collect();
        json!({"state": "loaded", "per_trailer": rows})
    };
    let (half, hidden) = (Some([50.0, 75.0]), Some("hidden"));
    for (load, said) in [
        (Value::Null, None),
        (json!({"state": "loaded", "band": [50, 75]}), None),
        (trailers(&[("front", Some("loaded"), half), ("rear", Some("loaded"), half)]), None),
        (trailers(&[("front", Some("empty"), Some([0.0, 10.0])), ("rear", Some("empty"), None)]), None),
        (trailers(&[("front", Some("loaded"), half)]), None),
        (trailers(&[("front", hidden, None)]), None),
        (
            trailers(&[("front", Some("loaded"), half), ("rear", hidden, None)]),
            Some("front trailer 50-75 % full; rear trailer not visible"),
        ),
        (
            trailers(&[("front", hidden, None), ("rear", hidden, None)]),
            Some("front trailer not visible; rear trailer not visible"),
        ),
        (
            trailers(&[("front", Some("loaded"), Some([75.0, 100.0])), ("rear", Some("loaded"), half)]),
            Some("front trailer 75-100 % full; rear trailer 50-75 % full"),
        ),
        (
            trailers(&[("front", Some("covered"), None), ("rear", None, None)]),
            Some("front trailer covered; rear trailer not known"),
        ),
        (
            trailers(&[("front", Some(""), None), ("rear", Some("empty"), None)]),
            Some("front trailer not known; rear trailer empty"),
        ),
    ] {
        let read = (!load.is_null()).then(|| Load::from_value(&load).unwrap());
        assert_eq!(trailer_words(read.as_ref()).as_deref(), said, "{load}");
        let visit = make_visit(json!({"load": load}));
        let lines: Vec<String> = describe("visit", &visit)
            .lines()
            .filter(|line| line.starts_with("  load by trailer: "))
            .map(str::to_owned)
            .collect();
        assert_eq!(lines, said.map(|said| format!("  load by trailer: {said}")).into_iter().collect::<Vec<_>>());
    }
    let one = Load::from_value(&trailers(&[("rear", hidden, None)])).unwrap();
    assert_eq!(trailer_load_words(&one.per_trailer[0]).as_deref(), Some("not visible"));
}

#[test]
fn rigs_in_pieces() {
    let sent = load("api/visits-pieces.json");
    let reports: Vec<VisitReport> =
        items(&sent["items"]).iter().map(|v| VisitReport::new(Visit::from_value(v).unwrap(), names())).collect();
    assert_eq!(reports.iter().map(VisitReport::complete).collect::<Vec<_>>(), [true, false, true]);
    let pieces = "near the camera it was boxed in pieces, and the pieces were joined to it";
    assert_eq!(
        reports.iter().map(VisitReport::notes).collect::<Vec<_>>(),
        [
            vec![pieces.to_owned()],
            vec![pieces.to_owned()],
            vec!["two stretches were joined by place and look".to_owned(), pieces.to_owned()],
        ]
    );
    assert_eq!(reports[1].why(), ["it was last seen inside, not at an edge of the view"]);
    assert_eq!(
        reports[1].describe().lines().skip(2).take(2).collect::<Vec<_>>(),
        [
            "  load: 50-75 % full (no change, 88 % sure)",
            "  load by trailer: front trailer 50-75 % full; rear trailer not visible",
        ]
    );
    let loads: Vec<Option<String>> = reports.iter().map(VisitReport::load).collect();
    assert_eq!(loads, [Some("empty".to_owned()), Some("50-75 % full".to_owned()), Some("covered".to_owned())]);
    assert!(!reports[0].describe().contains("load by trailer"));
    let resolved = Visit::from_value(&json!({"id": "v", "state": "closed", "start": "2026-12-03T05:31:20Z",
        "doubts": [{"code": "camera_id_reused"}]}))
    .unwrap();
    let report = VisitReport::new(resolved, names());
    assert!(report.complete());
    assert_eq!(report.notes(), ["a camera reused its track ID and the interpreter separated the two vehicle tracks"]);
    for (doubts, complete) in [(json!(["pieces"]), true), (json!(["lost_inside", "pieces"]), false)] {
        let codes: Vec<Value> = items(&doubts).iter().map(|code| json!({"code": code})).collect();
        let visit = json!({"id": "v", "state": "closed", "start": "2026-12-03T05:31:20Z", "doubts": codes});
        assert_eq!(Visit::from_value(&visit).unwrap().complete, complete, "{doubts}");
    }
}

#[test]
fn a_load_is_as_sure_as_the_less_sure_end() {
    let end = |sure: Option<f64>| json!({"load": {"state": "loaded", "band": [50, 75], "sure": sure}});
    for (came, went, sure) in [
        (Some(0.5), None, ""),
        (None, Some(0.5), ""),
        (Some(0.5), Some(0.4), ", 40 % sure"),
        (Some(0.3), Some(0.4), ", 30 % sure"),
    ] {
        let visit = make_visit(json!({
            "type": "semi_trailer", "arrived": end(came), "left": end(went), "load_change": "none",
        }));
        let said = describe("visit", &visit);
        assert_eq!(said.lines().nth(1).unwrap(), format!("  load: 50-75 % full (no change{sure})"));
    }
}

#[test]
fn stops_without_a_length() {
    let stop = |n: i32| {
        let length = if n == 0 || n == 4 { Value::Null } else { json!(n + 1) };
        json!({"start": format!("2026-12-03T05:0{n}:00Z"), "duration_s": length})
    };
    let visit = json!({
        "id": "v", "state": "closed", "start": "2026-12-03T05:00:00Z", "complete": true,
        "stops": (0..6).map(stop).collect::<Vec<_>>(),
    });
    let said = describe("visit", &visit);
    let wanted = [
        "  standing since 05:02:00Z",
        "  standing since 05:03:00Z",
        "  standing since 05:05:00Z",
        "  and 3 more stops, 2 s in all",
    ];
    assert_eq!(said.lines().skip(1).collect::<Vec<_>>(), wanted);
}

#[test]
fn what_has_no_start_or_no_end_says_no_time() {
    for end in ["from", "to"] {
        assert_eq!(describe("stream", &json!({"id": "s", end: "2026-12-03T05:00:00Z"})), "s: stream");
    }
    let (start, end) = ("2026-12-03T05:00:00Z", "2026-12-03T06:00:00Z");
    let buckets = json!([
        {"arrived": 1}, {"left": 1, "start": start}, {"left": 1, "end": end},
        {"arrived": 2, "start": start, "end": end},
    ]);
    let said = describe("counts", &json!({"buckets": buckets, "total": {"arrived": 3, "left": 2}}));
    assert_eq!(said.lines().skip(1).collect::<Vec<_>>(), ["  2026-12-03 05:00:00Z to 06:00:00Z: 2 came, 0 left"]);
}

/// Even with a speed: the state says it.
#[test]
fn what_stands_does_not_move() {
    let van = json!({
        "id": "a", "kind": "vehicle", "type": "van", "state": "standing", "speed_mps": 0.3,
        "since": "2026-12-03T05:30:00Z", "load": {"state": "loaded", "band": [5, 10]},
    });
    let said = describe("now", &json!({"place": "p", "time": "2026-12-03T05:31:00Z", "objects": [van]}));
    assert_eq!(said.lines().nth(1), Some("  van a, standing for 1 min, 5-10 % full"));
}

#[test]
fn a_zone_without_a_name_is_none() {
    let visit = json!({
        "id": "v", "state": "closed", "start": "2026-12-03T05:00:00Z", "complete": true,
        "stops": [{"start": "2026-12-03T05:00:10Z", "end": "2026-12-03T05:00:50Z", "zone": ""}],
        "zones": [{"zone": "", "start": "2026-12-03T05:00:00Z", "end": "2026-12-03T05:00:30Z", "whole": true}],
    });
    let report = VisitReport::new(Visit::from_value(&visit).unwrap(), names());
    assert_eq!(report.describe().lines().skip(1).collect::<Vec<_>>(), ["  stopped 40 s"]);
    assert_eq!(summarize([&report]).describe().lines().skip(2).collect::<Vec<_>>(), ["stops: 1, 40 s in all"]);
}

#[test]
fn a_summary_of_little() {
    let nothing = summarize([]);
    assert_eq!(nothing.describe(), "no visits");
    assert_eq!((nothing.first, nothing.last, nothing.mean_s), (None, None, None));
    assert_eq!((nothing.longest_s, nothing.longest_id), (None, None));
    let visit = Visit::from_value(&json!({"id": "v", "state": "open", "start": "2026-12-03T05:31:20Z"})).unwrap();
    let summary = summarize([&VisitReport::new(visit, names())]);
    let said = [
        "1 visit (kind not known), 2026-12-03 05:31:20Z to 05:31:20Z",
        "0 finished (0 complete, 0 not complete), 1 still here",
    ];
    assert_eq!(summary.describe(), said.join("\n"));
    assert_eq!(summary.to_value()["last"], "2026-12-03T05:31:20.000Z");
}

#[test]
fn a_time() {
    let t = DateTime::parse("2026-12-03T05:31:20.250Z").unwrap();
    assert_eq!(t.ms(), 1_796_275_880_250);
    assert_eq!(DateTime::from_ms(t.ms()), t);
    assert_eq!("2026-12-03 05:31:20.25+00:00".parse::<DateTime>().unwrap(), t);
    let error = "soon".parse::<DateTime>().unwrap_err();
    assert_eq!((error.code, error.message.as_str()), (ErrorCode::InvalidParam, "not a time: 'soon'"));
    assert_eq!(DateTime::from(std::time::SystemTime::from(t)), t);
    let before = DateTime::parse("1969-12-31T23:59:59.999Z").unwrap();
    assert_eq!((before.ms(), DateTime::from(std::time::SystemTime::from(before))), (-1, before));
    assert_eq!(
        (t + std::time::Duration::from_secs(1) - std::time::Duration::from_millis(1250)).to_string(),
        "2026-12-03T05:31:20.000Z"
    );
    assert_eq!((t + std::time::Duration::from_secs(1)).seconds_since(t), 1.0);
    // a result that is out of range is the first or the last time there is
    assert_eq!(DateTime::from_ms(i64::MIN).to_string(), "0001-01-01T00:00:00.000Z");
    assert_eq!((DateTime::from_ms(i64::MAX) + std::time::Duration::MAX).to_string(), "9999-12-31T23:59:59.999Z");
    assert_eq!((DateTime::from_ms(i64::MIN) - std::time::Duration::MAX).to_string(), "0001-01-01T00:00:00.000Z");
    assert!((DateTime::now().ms() - t.ms()).abs() < 10 * 366 * 86_400_000);
}

/// Every month of the first and the last years there are, and of those around a leap day that is or is not there.
#[test]
fn the_calendar() {
    const DAY: i64 = 86_400_000;
    let lengths = [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    let mut first = DateTime::parse("0001-01-01T00:00:00Z").unwrap().ms();
    for year in 1..=9999 {
        let leap = year % 400 == 0 || year % 4 == 0 && year % 100 != 0;
        let checked = year <= 410 || (1590..=2410).contains(&year) || year >= 9990;
        for (month, length) in (1..).zip(lengths) {
            let days = if month == 2 && leap { 29 } else { length };
            let time = |day: i64| format!("{year:04}-{month:02}-{day:02}T00:00:00.000Z");
            for day in [1, days].into_iter().filter(|_| checked) {
                let t = DateTime::from_ms(first + (day - 1) * DAY);
                assert_eq!((DateTime::parse(&time(day)), t.to_string()), (Some(t), time(day)));
            }
            assert!(!checked || DateTime::parse(&time(days + 1)).is_none(), "{}", time(days + 1));
            first += days * DAY;
        }
    }
    assert_eq!(first - 1, DateTime::parse("9999-12-31T23:59:59.999Z").unwrap().ms());
    for none in ["0000-12-31T00:00:00Z", "2026-00-01T00:00:00Z", "2026-13-01T00:00:00Z", "2026-01-00T00:00:00Z"] {
        assert_eq!(DateTime::parse(none), None);
    }
}

/// How many digits the numbers of a relative time may have.
#[test]
fn digits_of_relative_times() {
    let (newest, start) = ("2026-12-03T05:00:00Z", "2026-12-03T04:00:00Z");
    let read = |text: &str| resolve(text, "from", DateTime::parse(newest), DateTime::parse(start));
    for (text, time) in [
        ("-000000001h", "04:00:00.000"),
        ("-1.125s", "04:59:58.875"),
        ("+0001:00:00", "05:00:00.000"),
        ("+1:00:00", "05:00:00.000"),
        ("+00:00:01.123456789", "04:00:01.123"),
    ] {
        assert_eq!(read(text).unwrap().to_string(), format!("2026-12-03T{time}Z"), "{text}");
    }
    for text in
        ["-0000000001h", "-1.1250s", "+00001:00:00", "+00:00:01.1234567890", "+00:00:001", "+00:00:1", "+0:0:00"]
    {
        let error = read(text).unwrap_err();
        assert_eq!((error.code, error.field.as_deref()), (ErrorCode::InvalidParam, Some("from")), "{text}");
    }
    let never = When::from(f64::NAN);
    let field = |error: OutdoorsError| error.field.unwrap();
    assert_eq!(field(window(Some(&never), None, None, None).unwrap_err()), "since");
    assert_eq!(field(window(None, Some(&never), None, None).unwrap_err()), "until");
}

#[test]
fn a_time_argument() {
    let t = DateTime::parse("2026-12-03T05:31:20.250Z").unwrap();
    let said = |when: When| when.param("at").unwrap();
    assert_eq!(said(t.into()), "2026-12-03T05:31:20.250Z");
    assert_eq!(said(std::time::SystemTime::from(t).into()), "2026-12-03T05:31:20.250Z");
    assert_eq!(said(1_796_275_880.25.into()), "2026-12-03T05:31:20.250Z");
    assert_eq!(said(" -15m ".to_owned().into()), "-15m");
    assert_eq!(said("2026-12-03".into()), "2026-12-03");
    for wrong in [f64::NAN, f64::INFINITY, 1e11 + 1.0, -1e11 - 1.0] {
        let error = When::from(wrong).param("at").unwrap_err();
        assert_eq!((error.code, error.field.as_deref()), (ErrorCode::InvalidParam, Some("at")), "{wrong}");
    }
}
