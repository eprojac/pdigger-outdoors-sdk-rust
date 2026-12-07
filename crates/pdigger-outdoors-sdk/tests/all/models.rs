//! Reading leniently: wrong types read as missing, unknown fields are kept, and only what an object cannot do without is
//! required. And the one error type.

use std::error::Error;

use pdigger_outdoors_sdk::{
    Alignment, AlignmentBrief, AlignmentPair, AlignmentStream, CameraView, Cargo, Clock, Colors, CountBucket, Counts,
    Disagreement, Doubt, ErrorCode, Event, Frame, FrameObject, Gate, GateCrossing, Health, Load, Message, ModelInfo,
    Now, OutdoorsError, Path, Person, Place, PlaceCamera, Point, Recording, RecordingHeader, Replay, Result, Root,
    Sighting, Stop, Stream, TrailerLoad, Visit, VisitReport, YardObject, Zone, ZoneStay,
};
use serde_json::{Value, json};

use crate::support::{error, yard_file, yard_recording};

const T: &str = "2026-12-03T05:31:20.250Z";

macro_rules! models {
    ($($model:ident)*) => {
        /// The names of all models.
        pub const MODELS: &[&str] = &[$(stringify!($model)),*];

        /// Reads a model: what it gives again, and its `{:?}` text.
        pub fn read_model(name: &str, value: &Value) -> Result<(Value, String)> {
            match name {
                $(stringify!($model) => $model::from_value(value).map(|m| (m.to_value(), format!("{m:?}"))),)*
                _ => panic!("{name}"),
            }
        }
    };
}

models! {
    Alignment AlignmentBrief AlignmentPair AlignmentStream CameraView Cargo Clock Colors CountBucket Counts Disagreement
    Doubt Event Frame FrameObject Gate GateCrossing Health Load ModelInfo Now Path Person Place PlaceCamera Point
    RecordingHeader Root Sighting Stop Stream TrailerLoad Visit YardObject Zone ZoneStay
}

/// What an object reads and gives again.
fn again(name: &str, value: &Value) -> Result<Value> {
    read_model(name, value).map(|(value, _)| value)
}

#[test]
fn what_is_needed() {
    let needed = [
        ("Stream", json!({"id": "s"})),
        ("Place", json!({"id": "p"})),
        ("Zone", json!({"id": "z"})),
        ("Gate", json!({"id": "g"})),
        ("PlaceCamera", json!({"stream": "s"})),
        ("YardObject", json!({"id": "o"})),
        ("FrameObject", json!({"id": "o"})),
        ("Now", json!({"place": "p"})),
        ("Stop", json!({"start": T})),
        ("ZoneStay", json!({"zone": "z", "start": T})),
        ("GateCrossing", json!({"time": T})),
        ("CameraView", json!({"stream": "s"})),
        ("Doubt", json!({"code": "gap"})),
        ("TrailerLoad", json!({"position": "front"})),
        ("Visit", json!({"id": "v", "state": "open", "start": T})),
        ("Event", json!({"time": T, "kind": "moving"})),
        ("Point", json!({"time": T})),
        ("Path", json!({"visit": "v"})),
        ("AlignmentStream", json!({"stream": "s"})),
        ("AlignmentPair", json!({"a": "s", "b": "t"})),
        ("Alignment", json!({"place": "p", "state": "single"})),
        ("Frame", json!({"stream": "s", "g": 5, "time": T})),
        ("RecordingHeader", json!({"schema": "om3-record-1"})),
    ];
    for (name, least) in &needed {
        let mut full = least.clone();
        full["future"] = json!({"x": [1]});
        assert_eq!(again(name, &full).unwrap(), full, "{name}");
        for key in least.as_object().unwrap().keys() {
            for wrong in [Value::Null, json!([]), json!({}), json!(true)] {
                let mut damaged = least.clone();
                damaged[key] = wrong;
                assert_eq!(error(again(name, &damaged)).code, ErrorCode::Decode, "{name} {damaged}");
            }
        }
    }
    // these can do without anything
    let nothing = ["AlignmentBrief", "Cargo", "Clock", "Colors", "CountBucket", "Counts", "Disagreement", "Health"];
    let nothing = nothing.into_iter().chain(["Load", "ModelInfo", "Person", "Root", "Sighting"]);
    for name in nothing.clone() {
        assert_eq!(again(name, &json!({"future": 1})).unwrap(), json!({"future": 1}), "{name}");
    }
    for name in nothing.chain(needed.iter().map(|(name, _)| *name)) {
        assert_eq!(error(again(name, &json!([]))).message, format!("{name}: not a JSON object"));
    }
    assert_eq!(error(again("Visit", &json!({"id": "v", "start": T}))).message, "Visit: no 'state'");
    assert_eq!(error(again("Frame", &json!({"stream": "s", "time": T}))).message, "Frame: no whole number 'g'");
    assert_eq!(error(again("Point", &json!({"time": "soon"}))).message, "Point: no time 'time'");
}

#[test]
fn each_trailer_of_a_rig() {
    type Row = (String, Option<String>, Option<[f64; 2]>, Option<String>);
    let sent = crate::support::load("api/visits-pieces.json");
    let rigs: Vec<Visit> = sent["items"].as_array().unwrap().iter().map(|v| Visit::from_value(v).unwrap()).collect();
    let rows: Vec<Vec<Row>> = rigs
        .iter()
        .map(|v| {
            let rows = &v.load.as_ref().unwrap().per_trailer;
            rows.iter().map(|t| (t.position.clone(), t.state.clone(), t.band, t.text.clone())).collect()
        })
        .collect();
    let row = |position: &str, state: Option<&str>, band: Option<[f64; 2]>, text: &str| {
        (position.to_owned(), state.map(str::to_owned), band, Some(text.to_owned()))
    };
    assert_eq!(
        rows,
        [
            vec![
                row("front", Some("empty"), Some([0.0, 10.0]), "empty"),
                row("rear", Some("empty"), Some([0.0, 10.0]), "empty")
            ],
            vec![
                row("front", Some("loaded"), Some([50.0, 75.0]), "loaded, about 50-75 % full"),
                row("rear", Some("hidden"), None, "load not visible from here"),
            ],
            vec![row("front", Some("covered"), None, "covered"), row("rear", None, None, "load not established")],
        ]
    );
    assert_eq!(rigs.iter().map(|v| v.complete).collect::<Vec<_>>(), [true, false, true]);
    let load = rigs[1].load.as_ref().unwrap();
    assert_eq!(load.per_trailer[0].to_value(), sent["items"][1]["load"]["per_trailer"][0]);
    assert_eq!(load.to_value()["per_trailer"], sent["items"][1]["load"]["per_trailer"]);
    for odd in [Value::Null, json!("two"), json!({"position": "front"}), json!([5, {"state": "loaded"}])] {
        let v = Visit::from_value(&json!({"id": "v", "state": "closed", "start": T, "load": {"per_trailer": odd}}));
        assert_eq!(v.unwrap().load.unwrap().per_trailer, vec![]);
    }
    let older = Visit::from_value(&crate::support::load("api/visit.json")).unwrap();
    assert_eq!(older.load.unwrap().per_trailer, Vec::<TrailerLoad>::new());
}

#[test]
fn wrong_types_read_as_missing() {
    let v = Visit::from_value(&json!({
        "id": "v", "state": "closed", "start": T, "end": 5, "duration_s": "long", "type": 7, "trailers": 1.5,
        "load": "full", "stops": {"a": 1}, "zones": [5, {"zone": "z"}, {"zone": "z", "start": T, "end": "x"}],
        "cameras": [{"stream": "a", "tracks": ["v1", 5]}, {}], "doubts": [{"code": "gap"}, {"text": "x"}],
        "complete": "yes", "picture": 1, "rev": true, "colors": {"cab": 5, "body": "red"}, "model": {"name": "m"},
    }))
    .unwrap();
    assert_eq!((v.end, v.duration_s, v.type_, v.trailers), (None, None, None, None));
    assert_eq!((v.load, v.stops, v.rev, v.picture), (None, vec![], None, false));
    assert_eq!(v.zones.iter().map(|z| (z.zone.as_str(), z.end)).collect::<Vec<_>>(), [("z", None)]);
    assert_eq!((v.cameras.len(), &v.cameras[0].tracks), (1, &vec!["v1".to_owned()]));
    assert_eq!((v.doubts.len(), v.doubts[0].code.as_str(), v.complete), (1, "gap", false));
    let colors = v.colors.unwrap();
    assert_eq!((colors.cab, colors.body.as_deref(), v.model.as_deref()), (None, Some("red"), Some("m")));
    // a nested object that does not decode takes the whole one with it
    let brief = json!({"place": "p", "alignment": {"state": "aligned", "text": "fine"}});
    assert_eq!(Now::from_value(&brief).unwrap().alignment.unwrap().text.as_deref(), Some("fine"));
}

#[test]
fn what_follows_from_the_rest() {
    let visit = |more: Value| {
        let mut visit = json!({"id": "v", "state": "closed", "start": T});
        visit.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        Visit::from_value(&visit).unwrap()
    };
    let v = visit(json!({"end": "2026-12-03T05:31:30.750Z"}));
    assert_eq!((v.duration_s, v.complete), (Some(10.5), true));
    assert_eq!(visit(json!({"duration_s": -5})).duration_s, Some(0.0));
    assert!(!visit(json!({"state": "open"})).complete);
    assert!(visit(json!({"doubts": [{"code": "stitched"}]})).complete);
    assert!(!visit(json!({"doubts": [{"code": "stitched"}, {"code": "gap"}]})).complete);
    let objects = json!([{"id": "a", "kind": "vehicle"}, {"id": "b", "kind": "person"}]);
    let now = Now::from_value(&json!({"place": "p", "objects": objects})).unwrap();
    assert_eq!((now.vehicles, now.people), (1, 1));
    let now = Now::from_value(&json!({"place": "p", "objects": objects, "vehicles": 4, "people": 0})).unwrap();
    assert_eq!((now.vehicles, now.people), (4, 0));
    let person = Person::from_value(&json!({"hi_vis": 0.5, "hard_hat": 0.49})).unwrap();
    assert_eq!((person.hi_vis, person.hard_hat), (Some(true), Some(false)));
    let person = Person::from_value(&json!({"hi_vis": true, "hard_hat": "yes"})).unwrap();
    assert_eq!((person.hi_vis, person.hard_hat), (Some(true), None));
    let stream = |model: Value| Stream::from_value(&json!({"id": "s", "model": model})).unwrap().model;
    assert_eq!(stream(json!("m")).as_deref(), Some("m"));
    assert_eq!(stream(json!({"name": "n"})).as_deref(), Some("n"));
    assert_eq!((stream(json!({})), stream(json!(5))), (None, None));
}

#[test]
fn objects_and_frames() {
    let o = YardObject::from_value(&json!({
        "id": "o", "position": {"x": 1, "y": "far"}, "size_m": [1, 2], "tracks": {"a": "v1", "b": 5},
        "boxes": {"a": [0, 0, 1, 1], "b": [0, 0, 1], "c": [0, 0, 1, "x"]},
    }))
    .unwrap();
    assert_eq!((o.x, o.y, o.size_m, o.position()), (Some(1.0), None, None, None));
    assert_eq!((json!(o.tracks), json!(o.boxes)), (json!({"a": "v1"}), json!({"a": [0.0, 0.0, 1.0, 1.0]})));
    let placed = json!({"id": "o", "position": {"x": 11.5, "y": 0}});
    assert_eq!(YardObject::from_value(&placed).unwrap().position(), Some((11.5, 0.0)));
    assert_eq!(FrameObject::from_value(&placed).unwrap().position(), Some((11.5, 0.0)));
    assert_eq!(FrameObject::from_value(&json!({"id": "o", "position": null})).unwrap().position(), None);
    let load = FrameObject::from_value(&json!({"id": "o", "load": {"p": 0.5}})).unwrap().load();
    assert_eq!(load, Some(json!({"p": 0.5})));
    assert_eq!(FrameObject::from_value(&json!({"id": "o", "load": 5})).unwrap().load(), None);
    let f = json!({"stream": "s", "g": 5.0, "time": T, "objects": [{"id": "x", "box": [0, 0, 1, 1]}, 5], "raw": 5});
    let f = Frame::from_value(&f).unwrap();
    assert_eq!((f.g, f.run, f.packet(), f.objects[0].box_), (5, 0, None, Some([0.0, 0.0, 1.0, 1.0])));
    let f =
        Frame::from_value(&json!({"stream": "s", "g": 5, "time": T, "run": 2, "raw": {"schema": "om1l1"}})).unwrap();
    assert_eq!((f.run, f.packet()), (2, Some(json!({"schema": "om1l1"}))));
}

#[test]
fn points_of_zones() {
    let zones = json!([{"id": "z", "polygon": [[0, 1], [2], "x", [3, 4.5]]}]);
    let place = Place::from_value(&json!({"id": "p", "zones": zones})).unwrap();
    assert_eq!(place.zones[0].polygon, [[0.0, 1.0], [3.0, 4.5]]);
}

#[test]
fn numbers() {
    let read = |x: Value| {
        let point = Point::from_value(&json!({"time": T, "x": x})).unwrap();
        let cargo = Cargo::from_value(&json!({"count": x})).unwrap();
        (point.x, cargo.count)
    };
    assert_eq!(read(json!(5)), (Some(5.0), Some(5)));
    assert_eq!(read(json!(5.0)), (Some(5.0), Some(5)));
    assert_eq!(read(json!(5.5)), (Some(5.5), None));
    assert_eq!(read(json!(true)), (None, None));
    assert_eq!(read(json!("5")), (None, None));
    assert_eq!(read(json!(null)), (None, None));
    let most = (1i64 << 53) - 1;
    assert_eq!(read(json!(most)), (None, Some(most)));
    assert_eq!(read(json!(-most)), (None, Some(-most)));
    assert_eq!(read(json!(most + 1)), (None, None));
    assert_eq!(read(json!(-most - 1)), (None, None));
    assert_eq!(read(json!(1e13)), (None, Some(10_000_000_000_000)));
    assert_eq!(read(json!(1e12)), (Some(1e12), Some(1_000_000_000_000)));
    assert_eq!(read(json!(-1e12)), (Some(-1e12), Some(-1_000_000_000_000)));
    assert_eq!(read(json!(1e300)), (None, None));
    assert_eq!(read(json!(u64::MAX)), (None, None));
    // a number that is too large for any type
    let line = format!("{{\"kind\":\"stream\",\"data\":{{\"id\":\"s\",\"height\":2,\"width\":1{}}}}}", "0".repeat(400));
    let recording = Recording::of_lines([line]).unwrap();
    let [Message::Stream(message)] = &recording.messages[..] else { panic!("{recording:?}") };
    assert_eq!((message.stream.width, message.stream.height), (None, Some(2)));
}

#[test]
fn a_message_keeps_what_came() {
    for (kind, data, id, time) in [
        ("visit", json!({"change": "opened", "visit": {"id": "v", "state": "open", "start": T}}), Some(7), Some(T)),
        ("event", json!({"time": T, "kind": "moving"}), Some(7), Some(T)),
        ("alignment", json!({"place": "p", "state": "single"}), Some(7), Some(T)),
        ("stream", json!({"id": "s"}), Some(7), Some(T)),
        ("now", json!({"place": "p"}), None, Some(T)),
        ("gap", json!({"missed": 3}), None, Some(T)),
        ("hello", json!({"boot": "b", "id": 5, "time": T}), None, None),
        ("bye", json!({"reason": "slow"}), None, None),
        ("weather", json!({"rain": true}), Some(7), Some(T)),
    ] {
        let line = json!({"id": 7, "time": T, "kind": kind, "data": data});
        let recording = Recording::of_lines([line.to_string()]).unwrap();
        let wanted = json!({"id": id, "time": time, "kind": kind, "data": data});
        assert_eq!(recording.messages.iter().map(Message::to_value).collect::<Vec<_>>(), [wanted]);
    }
}

#[test]
fn what_the_unit_says_of_itself() {
    let root = Root::from_value(&json!({"unit": {"id": "u"}, "links": {"self": "/"}, "limits": 5})).unwrap();
    assert_eq!((root.links(), root.limits()), (json!({"self": "/"}), json!({})));
    let root = Root::from_value(&json!({"links": [], "limits": {"page": 200}})).unwrap();
    assert_eq!((root.links(), root.limits()), (json!({}), json!({"page": 200})));
    let event = Event::from_value(&json!({"time": T, "kind": "left", "id": 7, "data": {"duration_s": 5}})).unwrap();
    assert_eq!((event.id.as_deref(), event.data(), event.duration_s), (Some("7"), json!({"duration_s": 5}), Some(5.0)));
    let visit = Visit::from_value(&json!({"id": "v", "state": "open", "start": T, "zones": [], "load": {}})).unwrap();
    assert_eq!(visit.describe(), "object v, since 2026-12-03 05:31:20Z, still here\n  load: not known");
    let report = VisitReport::new(visit.clone(), pdigger_outdoors_sdk::Names::default());
    assert_eq!(report, VisitReport::new(visit, pdigger_outdoors_sdk::Names::default()));
    assert!(format!("{report:?}").contains("\"v\""));
}

#[test]
fn every_message_says_what_it_is() {
    let recording = yard_recording();
    let described: Vec<String> = recording.messages.iter().map(Message::describe).collect();
    assert_eq!(described.len(), 72);
    for message in &recording.messages {
        let line = message.to_value();
        assert_eq!(line["kind"], message.kind());
        assert_eq!(line["data"], message.data());
        assert_eq!(line["id"].as_i64(), message.id());
        assert_eq!(line["time"].as_str().map(str::to_owned), message.time().map(|t| t.to_string()));
        assert!(message.time().is_some());
    }
    let header = recording.header.unwrap();
    assert_eq!(header.names().zone(Some("weighbridge"), "scale"), "Scale");
    assert_eq!(header.to_value()["schema"], "om3-record-1");
}

// ---- errors ---------------------------------------------------------------------------------------------------------
#[test]
fn codes_are_their_words() {
    let codes = [
        (ErrorCode::InvalidParam, "invalid_param"),
        (ErrorCode::NotFound, "not_found"),
        (ErrorCode::NoData, "no_data"),
        (ErrorCode::MethodNotAllowed, "method_not_allowed"),
        (ErrorCode::TooManyRequests, "too_many_requests"),
        (ErrorCode::Internal, "internal"),
        (ErrorCode::NotReady, "not_ready"),
        (ErrorCode::Forbidden, "forbidden"),
        (ErrorCode::Transport, "transport"),
        (ErrorCode::Decode, "decode"),
        (ErrorCode::StreamClosed, "stream_closed"),
        (ErrorCode::Timeout, "timeout"),
        (ErrorCode::WhichPlace, "which_place"),
        (ErrorCode::Io, "io"),
        (ErrorCode::Other("teapot".to_owned()), "teapot"),
    ];
    for (code, words) in codes {
        assert_eq!((code.as_str(), code.to_string().as_str()), (words, words));
        assert_eq!(ErrorCode::from(words), code);
        assert!(code == words && code == *words);
        assert!(code != "other" && code != *"other");
    }
}

#[test]
fn words_of_errors() {
    let error =
        OutdoorsError::new(ErrorCode::InvalidParam, "kind is vehicle, person").with_status(400).with_field("kind");
    assert_eq!(error.to_string(), "HTTP 400 invalid_param: kind is vehicle, person (field kind)");
    assert_eq!(format!("{error:?}"), "OutdoorsError(HTTP 400 invalid_param: kind is vehicle, person (field kind))");
    let plain = OutdoorsError::new(ErrorCode::Transport, "no reply").with_field("");
    assert_eq!(plain.to_string(), "transport: no reply");
    assert!(plain.source().is_none() && plain.is_retryable());
    let caused = OutdoorsError::from(std::io::Error::other("disk")).with_retry_ms(5);
    assert_eq!((caused.code.clone(), caused.retry_ms, caused.is_retryable()), (ErrorCode::Io, Some(5), false));
    assert_eq!(caused.clone().source().unwrap().to_string(), "disk");
    for (status, retryable) in [(429, true), (500, false), (502, true), (503, true), (504, true), (505, false)] {
        assert_eq!(OutdoorsError::new(ErrorCode::Internal, "").with_status(status).is_retryable(), retryable);
    }
}

/// A `Now` and an `Event` of a replay, which know what zones and gates are called, equal the same read from their JSON.
#[test]
fn models_are_equal_by_what_was_read() {
    let replay = Replay::open(yard_file()).unwrap().place("weighbridge").unwrap();
    let now = replay.now(()).unwrap();
    assert_eq!(Now::from_value(&now.to_value()).unwrap(), now);
    let event = replay.events(()).unwrap().into_iter().next().unwrap();
    assert_eq!(Event::from_value(&event.to_value()).unwrap(), event);
    assert_ne!(Event::from_value(&json!({"time": T, "kind": "left"})).unwrap(), event);
}
