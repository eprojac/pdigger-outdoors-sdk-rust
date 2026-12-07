//! The golden files: every recording, every damaged file, and the manifest; and how recordings are read and replayed.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use pdigger_outdoors_sdk::testing::{FakeUnit, make_visit, use_fake};
use pdigger_outdoors_sdk::transport::{Body, Response};
use pdigger_outdoors_sdk::{
    ErrorCode, EventsQuery, FollowQuery, Message, NowQuery, Recording, Replay, VisitsQuery, read_recording,
    read_recording_async,
};
use serde_json::{Value, json};

use crate::goldens::{Golden, goldens, page};
use crate::support::{
    VISIT, assert_same, error, fixture, headers, invalid, load, read, refused, yard_file, yard_recording,
};

fn files(folder: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() { found.extend(files(&path)) } else { found.push(path) }
    }
    found.sort();
    found
}

/// SHA-256 of some bytes (FIPS 180-4), so that the tests need no more crates.
fn sha256(data: &[u8]) -> String {
    let primes: Vec<u64> = (2u64..312).filter(|n| (2..*n).take_while(|d| d * d <= *n).all(|d| n % d != 0)).collect();
    let root = |n: u64, power: u32| {
        // the first 32 bits behind the point of the square or the cube root
        let (mut low, mut high) = (0u128, 1u128 << 40);
        while high - low > 1 {
            let mid = (low + high) / 2;
            if mid.pow(power) <= u128::from(n) << (32 * power) { low = mid } else { high = mid }
        }
        low as u32
    };
    let k: Vec<u32> = primes.iter().take(64).map(|p| root(*p, 3)).collect();
    let mut hash: Vec<u32> = primes.iter().take(8).map(|p| root(*p, 2)).collect();
    let mut padded = data.to_vec();
    padded.push(0x80);
    while padded.len() % 64 != 56 {
        padded.push(0);
    }
    padded.extend((data.len() as u64 * 8).to_be_bytes());
    for block in padded.chunks(64) {
        let mut w: Vec<u32> = block.chunks(4).map(|word| u32::from_be_bytes(word.try_into().unwrap())).collect();
        for i in 16..64 {
            let a = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let b = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w.push(w[i - 16].wrapping_add(a).wrapping_add(w[i - 7]).wrapping_add(b));
        }
        let mut v = hash.clone();
        for i in 0..64 {
            let s1 = v[4].rotate_right(6) ^ v[4].rotate_right(11) ^ v[4].rotate_right(25);
            let choice = (v[4] & v[5]) ^ (!v[4] & v[6]);
            let one = v[7].wrapping_add(s1).wrapping_add(choice).wrapping_add(k[i]).wrapping_add(w[i]);
            let s0 = v[0].rotate_right(2) ^ v[0].rotate_right(13) ^ v[0].rotate_right(22);
            let two = s0.wrapping_add((v[0] & v[1]) ^ (v[0] & v[2]) ^ (v[1] & v[2]));
            v.rotate_right(1);
            v[4] = v[4].wrapping_add(one);
            v[0] = one.wrapping_add(two);
        }
        hash.iter_mut().zip(v).for_each(|(hash, v)| *hash = hash.wrapping_add(v));
    }
    hash.iter().map(|word| format!("{word:08x}")).collect()
}

#[test]
fn the_fixtures_are_the_ones_listed() {
    assert_eq!(sha256(b""), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
    assert_eq!(sha256(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    let folder = fixture("");
    let there = files(&folder).into_iter().filter(|path| !path.ends_with("MANIFEST.json")).map(|path| {
        let bytes = std::fs::read(&path).unwrap();
        let name = path.strip_prefix(&folder).unwrap().to_str().unwrap().to_owned();
        (name, json!({"bytes": bytes.len(), "sha256": sha256(&bytes)}))
    });
    let there: BTreeMap<String, Value> = there.collect();
    let listed = load("MANIFEST.json")["files"].as_object().unwrap().clone();
    assert_eq!(there, listed.into_iter().collect());
}

/// A recording's golden files.
fn golden_folder(recording: &Path) -> PathBuf {
    let name = recording.file_name().unwrap().to_str().unwrap();
    fixture("golden").join(name.trim_end_matches(".gz").trim_end_matches(".ndjson"))
}

#[test]
fn golden_files_of_recordings() {
    let recordings = files(&fixture("recordings"));
    assert!(recordings.len() >= 4);
    for recording in recordings {
        let folder = golden_folder(&recording);
        let made = goldens(&recording).unwrap();
        for (name, golden) in &made {
            let what = format!("{}/{name}", folder.display());
            let wanted = read(folder.join(name));
            match golden {
                Golden::Text(text) => assert!(*text == wanted, "{what}\n{text}"),
                Golden::Data(data) => assert_same(data, &serde_json::from_str(&wanted).unwrap(), &what),
            }
        }
        let there: Vec<_> = files(&folder).iter().map(|path| path.file_name().unwrap().to_owned()).collect();
        assert_eq!(there.len(), made.len(), "{}", folder.display());
    }
}

#[test]
fn the_page_that_compares_the_languages() {
    let texts =
        ["yard", "messages", "versions", "reports", "follow", "events", "now", "counts", "alignment", "summary"];
    for recording in files(&fixture("recordings")) {
        let folder = golden_folder(&recording);
        let wanted: String = texts.map(|t| format!("== {t}.txt\n{}", read(folder.join(format!("{t}.txt"))))).concat();
        assert!(page(&recording).unwrap() == wanted, "{}", recording.display());
    }
    assert_eq!(error(page(&fixture("damaged/text.txt"))).code, ErrorCode::Decode);
}

fn what_is_read(path: &Path) -> Value {
    let recording = match read_recording(path) {
        Ok(recording) => recording,
        Err(error) => {
            let text = error.to_string().replacen(&*path.to_string_lossy(), "{path}", 1);
            return json!({"error": error.code.as_str(), "text": text});
        }
    };
    let header = recording.header.as_ref().map(|h| {
        json!({
            "unit_id": h.unit_id,
            "boot": h.boot,
            "time": h.time.map(|t| t.to_string()),
            "kinds": h.kinds,
            "places": h.places.iter().map(|p| &p.id).collect::<Vec<_>>(),
            "streams": h.streams.iter().map(|s| &s.id).collect::<Vec<_>>(),
            "alignments": h.alignments.iter().map(|a| &a.place).collect::<Vec<_>>(),
        })
    });
    let first: Vec<&Message> = recording.messages.iter().take(12).collect();
    let mut read = json!({
        "header": header,
        "messages": recording.messages.len(),
        "skipped": recording.skipped,
        "kinds": first.iter().map(|m| m.kind()).collect::<Vec<_>>(),
        "ids": first.iter().map(|m| m.id()).collect::<Vec<_>>(),
        "texts": first.iter().map(|m| m.describe()).collect::<Vec<_>>(),
    });
    if path.to_string_lossy().ends_with("huge-numbers.ndjson") {
        read["raw"] = recording.messages.iter().take(2).map(Message::to_value).collect();
    }
    read
}

#[test]
fn damaged_files() {
    let vectors = load("vectors/recordings.json");
    for (name, wanted) in vectors.as_object().unwrap() {
        let mut wanted = wanted.clone();
        if let Some(raw) = wanted.get_mut("raw") {
            // messages as JSON texts: compared as what they say, not byte for byte
            *raw = raw
                .as_array()
                .unwrap()
                .iter()
                .map(|text| serde_json::from_str::<Value>(text.as_str().unwrap()).unwrap())
                .collect();
        }
        assert_same(&what_is_read(&fixture(name)), &wanted, name);
    }
    let there = files(&fixture("damaged")).len() + files(&fixture("recordings")).len();
    assert_eq!(vectors.as_object().unwrap().len(), there);
}

#[test]
fn a_recording_in_memory() {
    let bytes = std::fs::read(fixture("recordings/no-header.ndjson.gz")).unwrap();
    let packed = Recording::of_bytes(&bytes).unwrap();
    assert!(packed.header.is_none());
    assert_eq!(packed.names(), pdigger_outdoors_sdk::Names::default());
    let text = read(yard_file());
    let recording = Recording::of_lines(text.lines()).unwrap();
    assert_eq!(recording.messages, yard_recording().messages);
    assert_eq!(recording.names().zone(Some("weighbridge"), "scale"), "Scale");
    let other = "{\"schema\":\"om3-record-9\"}";
    for error in [error(Recording::of_lines([other])), error(Recording::of_bytes(other.as_bytes()))] {
        assert_eq!(error.message, "recording: not an om3-record-1 recording (its schema is \"om3-record-9\")");
    }
}

#[test]
fn a_recording_that_is_not_there() {
    let error = error(read_recording("nothing/there.ndjson"));
    assert_eq!(error.code, ErrorCode::Io);
    assert!(error.message.starts_with("nothing/there.ndjson: "), "{error}");
    assert!(std::error::Error::source(&error).is_some());
}

fn served(body: impl Into<bytes::Bytes>) -> Response {
    Response::new(200, headers([]), Body::of_bytes(body.into()))
}

#[tokio::test]
async fn a_recording_at_an_address() {
    let fake = FakeUnit::new();
    let _using = use_fake(&fake);
    fake.close_visit(make_visit(json!({"type": "car"})));
    let url = "http://outdoors-orin.local:8130/api/v3/export";
    // in async code, and (in a thread of its own) in code that is not
    assert_eq!(Replay::open_async(url).await.unwrap().visits(()).unwrap().len(), 1);
    let replay = Replay::open(url).unwrap();
    assert_eq!((replay.source(), replay.messages().len()), (url, 1));
    let signed = format!("{url}?kinds=visit");
    let replay_signed = Replay::open(&signed).unwrap();
    assert_eq!((format!("{replay_signed:?}"), replay_signed.source()), (format!("Replay({url})"), signed.as_str()));
    assert_eq!(read_recording(url).unwrap().messages, replay.messages());
    let file = read_recording_async(yard_file().to_str().unwrap()).await.unwrap();
    assert_eq!(file.messages, yard_recording().messages);
    let asked = fake.requests().pop().unwrap();
    assert_eq!(asked.headers.get("accept"), Some("*/*"));
    assert!(asked.headers.get("user-agent").unwrap().starts_with("pdigger-outdoors-sdk-rust/"));
    // an error reply, no reply, and something that is no recording
    fake.fail("exportLog", ());
    let refused = error(Replay::open(url));
    assert_eq!(refused.to_string(), "HTTP 503 not_ready: the unit is starting");
    fake.disconnect("exportLog", 1);
    assert_eq!(error(Replay::open(url)).to_string(), format!("transport: {url}: connection refused"));
    fake.reply("exportLog", served("no recording"));
    let error = error(Replay::open(url));
    assert_eq!(error.message, format!("{url}: not an om3-record-1 recording (nothing in it is a message)"));
}

#[tokio::test(start_paused = true)]
async fn an_address_with_nothing_there() {
    let fake = FakeUnit::new();
    let _using = use_fake(&fake);
    let url = "http://fake/api/v3/export";
    for (status, code) in [(400, ErrorCode::InvalidParam), (404, ErrorCode::NotFound)] {
        fake.reply("exportLog", Response::new(status, headers([]), Body::of_bytes("nothing")));
        let error = error(read_recording_async(url).await);
        assert_eq!((error.code, error.status, error.message.as_str()), (code, Some(status), "nothing"));
    }
    // a silent one is waited for half a minute
    fake.reply("exportLog", Response::new(200, headers([]), Body::of_pieces(futures::stream::pending())));
    let begun = tokio::time::Instant::now();
    let silent = error(read_recording_async(url).await);
    assert_eq!(silent.to_string(), format!("transport: {url}: nothing came for 30 s"));
    assert_eq!(begun.elapsed().as_secs(), 30);
}

#[tokio::test]
async fn an_address_where_nothing_listens() {
    let nothing = error(read_recording_async("http://127.0.0.1:9/x").await);
    assert_eq!(nothing.code, ErrorCode::Transport);
    assert!(nothing.message.starts_with("http://127.0.0.1:9/x: "), "{nothing}");
}

#[tokio::test]
async fn a_message_hides_the_secrets_of_an_address() {
    let fake = FakeUnit::new();
    let _using = use_fake(&fake);
    fake.reply("exportLog", served(b"\x1f\x8bno gzip data".to_vec()));
    let bad = error(read_recording_async("http://fake/api/v3/export?kinds=visit#hidden").await);
    assert_eq!(bad.to_string(), "decode: http://fake/api/v3/export: bad gzip data");
    let user = error(read_recording_async("http://me:hidden@fake/api/v3/export").await);
    assert_eq!(user.to_string(), "invalid_param: no user or password in a recording's address (field url)");
    let cut = error(read_recording_async("http://me:hid/den@fake/api/v3/export").await);
    assert_eq!(cut.to_string(), "invalid_param: not an address: 'http://fake/api/v3/export' (field url)");
}

#[test]
fn a_schema_in_a_few_words() {
    for (schema, said) in [
        ("5", "a number"),
        ("[1]", "an array"),
        (r#"{"a":1}"#, "an object"),
        ("true", "true"),
        ("null", "null"),
        (r#""a\b\f\n\r\t\u0001\u2028\"\\ü""#, "\"a\\b\\f\\n\\r\\t\\u0001\u{2028}\\\"\\\\ü\""),
    ] {
        let wrong = error(Recording::of_lines([format!(r#"{{"schema":{schema}}}"#)]));
        assert_eq!(
            wrong.message,
            format!("recording: not an om3-record-1 recording (its schema is {said})"),
            "{schema}"
        );
    }
}

#[test]
fn a_wrong_sum_is_bad_data() {
    let mut data = std::fs::read(fixture("recordings/no-header.ndjson.gz")).unwrap();
    let sum = data.len() - 8;
    data[sum] ^= 0xff;
    assert_eq!(error(Recording::of_bytes(&data)).message, "recording: bad gzip data");
}

#[tokio::test]
async fn packed_data_with_a_fault() {
    let mut data = std::fs::read(fixture("recordings/no-header.ndjson.gz")).unwrap();
    let half = data.len() / 2;
    data[half..].fill(0xff);
    let fake = FakeUnit::new();
    let _using = use_fake(&fake);
    fake.reply("exportLog", served(data.clone()));
    for error in [error(read_recording_async("http://fake/api/v3/export").await), error(Recording::of_bytes(&data))] {
        assert_eq!(error.code, ErrorCode::Decode);
        assert!(error.message.ends_with(": the gzip data ends early (the file is cut off)"), "{error}");
    }
}

#[tokio::test]
async fn a_recording_that_is_elsewhere() {
    let fake = FakeUnit::new();
    let _using = use_fake(&fake);
    let url = "http://fake/api/v3/export";
    let moved_so = |status, to: &str| Response::new(status, headers([("Location", to)]), Body::of_bytes(""));
    let moved = |to: &str| moved_so(302, to);
    fake.reply("exportLog", moved("export?place=weighbridge"));
    fake.reply("exportLog", moved("http://other/api/v3/export"));
    read_recording_async(url).await.unwrap();
    let asked: Vec<(String, bool)> =
        fake.requests().into_iter().map(|seen| (seen.path, seen.params.contains_key("place"))).collect();
    let path = || "/api/v3/export".to_owned();
    assert_eq!(asked, [(path(), false), (path(), true), (path(), false)]);
    for status in [301, 303, 307, 308] {
        fake.reply("exportLog", moved_so(status, "http://other/api/v3/export"));
        read_recording_async(url).await.unwrap();
    }
    // other replies do not say where else it is
    for (status, code) in [(304, "decode"), (404, "not_found")] {
        fake.reply("exportLog", moved_so(status, "http://other/api/v3/export"));
        assert_eq!(error(read_recording_async(url).await).code, ErrorCode::from(code));
    }
    // round and round
    (0..21).for_each(|_| fake.reply("exportLog", moved(url)));
    assert_eq!(error(read_recording_async(url).await).message, format!("{url}: too many redirects"));
    // an address that is none, or that holds a user, is not asked
    for (to, fault) in [
        ("http://[", "not an address: 'http://['"),
        ("ftp://other/x", "not an address: 'ftp://other/x'"),
        ("http://me:hidden@other/x?sig=1", "no user or password in a recording's address"),
    ] {
        fake.reply("exportLog", moved(to));
        let asked = fake.requests().len();
        let refused = error(read_recording_async(url).await);
        assert_eq!(refused.to_string(), format!("transport: {url}: a redirect is not followed: {fault}"));
        assert_eq!(fake.requests().len(), asked + 1);
    }
}

#[test]
fn what_a_replay_is_of() {
    let replay = Replay::of(yard_recording());
    assert_eq!((replay.source(), replay.skipped()), ("recording", 0));
    assert_eq!(replay.header().unwrap().unit_id.as_deref(), Some("yard-unit"));
    let data = replay.to_value();
    assert_eq!((data["places"].as_u64(), data["unit_name"].as_str()), (Some(3), Some("Yard unit")));
    assert_eq!(
        (&data["start"], &data["end"]),
        (&json!("2026-10-27T08:15:00.000Z"), &json!("2026-12-03T07:00:00.000Z"))
    );
    let lines = Replay::of_lines(read(yard_file()).lines()).unwrap();
    assert_eq!(lines.describe(), replay.describe());
    assert_eq!(format!("{replay:?}"), "Replay(recording)");
    let nothing = Replay::of_lines(["{\"schema\":\"om3-record-1\"}"]).unwrap();
    assert_eq!(nothing.describe(), "recording: 0 places, 0 streams, 0 messages, 0 visits");
    assert_eq!(nothing.to_value()["start"], Value::Null);
    assert_eq!(error(nothing.bounds(None)).message, "there is no data");
    assert_eq!(error(Replay::of_lines([""; 0])).code, ErrorCode::Decode);
    assert_eq!(error(Replay::open(fixture("damaged/empty.ndjson"))).code, ErrorCode::Decode);
}

#[test]
fn what_a_replay_is_asked() {
    let replay = Replay::of(yard_recording());
    // ids that are not there
    let missing = |field: &str| (ErrorCode::NotFound, Some(field.to_owned()));
    assert_eq!(refused(replay.place("nowhere")), missing("place"));
    assert_eq!(refused(replay.stream("nothing")), missing("stream"));
    assert_eq!(refused(replay.visit("nothing")), missing("visit"));
    assert_eq!(refused(replay.alignment("nowhere")), missing("place"));
    assert_eq!(refused(replay.now("nowhere")), missing("place"));
    // a filter of a list that is not there is a wrong parameter, as the unit says
    assert_eq!(refused(replay.visits("nowhere")), invalid("place"));
    assert_eq!(refused(replay.visits(VisitsQuery::new().stream("nothing"))), invalid("stream"));
    let elsewhere = VisitsQuery::new().place("north-gate").stream("cam-a");
    let words = "invalid_param: stream 'cam-a' is not at place 'north-gate' (field stream)";
    assert_eq!(replay.visits(elsewhere).unwrap_err().to_string(), words);
    // what is checked before anything else
    assert_eq!(refused(replay.visits(VisitsQuery::new().kind("boat"))), invalid("kind"));
    assert_eq!(refused(replay.visits(VisitsQuery::new().limit(0))), invalid("limit"));
    assert_eq!(refused(replay.at(f64::NAN, "weighbridge")), invalid("at"));
    assert_eq!(refused(replay.at("soon", "weighbridge")), invalid("at"));
    assert_eq!(refused(replay.now(())), (ErrorCode::WhichPlace, Some("place".to_owned())));
    assert_eq!(refused(replay.picture("cam-a")), (ErrorCode::NoData, None));
    let window = VisitsQuery::new().since("2026-12-03").until("2026-12-01");
    assert_eq!(refused(replay.visits(window)), invalid("from"));
    let odd = EventsQuery::new().since("soon");
    assert_eq!(refused(replay.events(odd)), invalid("from"));
    // an error is the first item of what goes on
    assert_eq!(refused(replay.follow(FollowQuery::new().kind("boat")).next().unwrap()), invalid("kind"));
    assert_eq!(refused(replay.follow(FollowQuery::new().since(f64::NAN)).next().unwrap()), invalid("since"));
    assert_eq!(
        refused(replay.watch(NowQuery::new().kind("boat").place("weighbridge")).next().unwrap()),
        invalid("kind")
    );
    assert_eq!(refused(replay.watch(()).next().unwrap()).0, ErrorCode::WhichPlace);
}

/// Those whose last time (the end, or the start and the length) is that moment or later.
#[test]
fn follow_since_a_moment() {
    let a = json!({"id": "a", "start": "2026-12-03T05:00:00Z", "end": "2026-12-03T05:10:00Z"});
    let b = json!({
        "id": "b", "start": "2026-12-03T05:00:00Z", "end": null, "duration_s": 1200.4996, "state": "closed",
    });
    let c = json!({"id": "c", "start": "2026-12-03T05:00:00Z", "end": "2026-12-03T05:30:00Z"});
    let closed = [a, b, c]
        .map(|visit| json!({"kind": "visit", "data": {"change": "closed", "visit": make_visit(visit)}}).to_string());
    let replay = Replay::of_lines(closed).unwrap();
    for (since, ids) in
        [("05:10:00.000", "abc"), ("05:10:00.001", "bc"), ("05:20:00.500", "bc"), ("05:20:00.501", "c"), ("05:31", "")]
    {
        let query = FollowQuery::new().since(format!("2026-12-03T{since}Z"));
        let mut found: Vec<String> = replay.follow(query).map(|report| report.unwrap().id().to_owned()).collect();
        found.sort();
        assert_eq!(found.concat(), ids, "{since}");
    }
}

#[test]
fn what_a_replay_shows() {
    let replay = Replay::of(yard_recording());
    let seen: Vec<_> = replay.watch("weighbridge").map(Result::unwrap).collect();
    assert_eq!(seen.len(), 5);
    let people = replay.watch(NowQuery::new().place("weighbridge").kind("person")).map(Result::unwrap);
    assert!(people.into_iter().all(|now| now.vehicles == 0));
    let of_camera = replay.stream("cam-b").unwrap().watch(()).map(Result::unwrap);
    assert!(
        of_camera
            .flat_map(|now| now.objects)
            .all(|o| o.cameras.iter().any(|c| c == "cam-b") || o.tracks.contains_key("cam-b"))
    );
    // what it knows of zones, in every report
    assert!(replay.visit(VISIT).unwrap().describe().contains("stopped 1 min 58 s on Scale"));
    let reports: Vec<_> = replay.follow(FollowQuery::new().since("-20m")).map(Result::unwrap).collect();
    assert!(!reports.is_empty() && reports.len() < replay.follow(()).count());
    assert_eq!(replay.summary().unwrap().visits, replay.visits(VisitsQuery::new().kind("all")).unwrap().len() as i64);
    // a narrowed replay, and one that is narrowed again
    let north = replay.place("north-gate").unwrap();
    assert_eq!(north.streams().unwrap().iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["gate-a", "gate-b"]);
    assert_eq!(north.stream("cam-b").unwrap().places().unwrap()[0].id, "weighbridge");
    assert_eq!(north.visits(VisitsQuery::new().stream("gate-a")).unwrap().len(), 2);
    assert_eq!(north.visits("weighbridge").unwrap().len(), 10);
}

#[test]
fn what_a_visit_says_of_a_moment() {
    let visit = json!({
        "id": "v", "state": "closed", "place": "p", "kind": "vehicle",
        "start": "2026-12-03T05:00:00Z", "end": "2026-12-03T05:10:00Z",
        // in z twice at once, and still in y
        "zones": [
            {"zone": "z", "start": "2026-12-03T05:00:00Z", "end": "2026-12-03T05:05:00Z"},
            {"zone": "z", "start": "2026-12-03T05:04:00Z", "end": "2026-12-03T05:06:00Z"},
            {"zone": "y", "start": "2026-12-03T05:04:00Z"},
        ],
        // one camera without tracks, one with two
        "cameras": [
            {"stream": "a", "start": "2026-12-03T05:00:00Z"},
            {"stream": "b", "start": "2026-12-03T05:00:00Z", "tracks": ["7", "8"]},
        ],
    });
    let header = json!({"schema": "om3-record-1", "places": [{"id": "p"}]});
    let closed = json!({"id": 1, "kind": "visit", "data": {"change": "closed", "visit": visit}});
    let replay = Replay::of_lines([header.to_string(), closed.to_string()]).unwrap();
    let object = &replay.at("2026-12-03T05:04:30Z", ()).unwrap().objects[0];
    assert_eq!(
        (&object.zones[..], &object.cameras[..]),
        (&["z", "y"].map(String::from)[..], &["a", "b"].map(String::from)[..])
    );
    assert_eq!(serde_json::to_value(&object.tracks).unwrap(), json!({"b": "8"}));
}

#[test]
fn counts_of_a_stream_are_of_its_place() {
    let replay = Replay::of(yard_recording());
    let counts = replay.stream("cam-c").unwrap().counts(pdigger_outdoors_sdk::CountsQuery::new().kind("all")).unwrap();
    assert_eq!((counts.place.as_deref(), counts.total.arrived), (Some("weighbridge"), 4));
    // a stream that says no place: the only one there is
    let lines = ["{\"schema\":\"om3-record-1\",\"streams\":[{\"id\":\"x\"}],\"places\":[{\"id\":\"p\"}]}".to_owned()];
    let visit = make_visit(json!({"place": "p", "cameras": ["x"]}));
    let closed = json!({"id": 1, "kind": "visit", "data": {"change": "closed", "visit": visit}}).to_string();
    let replay = Replay::of_lines(lines.into_iter().chain([closed])).unwrap();
    assert_eq!(replay.stream("x").unwrap().counts(()).unwrap().place.as_deref(), Some("p"));
    assert_eq!(replay.stream("x").unwrap().now(()).unwrap().place, "p");
}
