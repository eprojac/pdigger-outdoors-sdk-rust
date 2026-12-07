//! Every example runs against a fake unit and says what it should.

use pdigger_outdoors_sdk::testing::{Failure, FakeUnit};
use pdigger_outdoors_sdk::{ErrorCode, Replay};

use crate::docs::{InFolder, examples, run, stem};
use crate::support::{error, frames, read, yard_builder, yard_unit};

/// An example, its arguments, and two things it says.
const SAID: [(&str, &[&str], [&str; 2]); 13] = [
    ("quickstart", &[], ["weighbridge, 2026-12-03 07:00:00Z, live: 1 vehicle, 1 person", "still here"]),
    ("follow", &[], ["person weighbridge-P000004, 2026-12-03 06:12:00Z", "forklift weighbridge-V000026"]),
    (
        "watch",
        &["weighbridge"],
        ["weighbridge, 2026-12-03 06:57:06Z, live: nothing there", "person weighbridge-P000005, standing for 50 s"],
    ),
    ("history_to_csv", &["2026-10-27", "x.csv"], ["4 visits in x.csv", ""]),
    ("counts", &[], ["all places, vehicles, 2026-12-01 07:00:00Z to 2026-12-03 07:00:00Z: 12 came", "stay: "]),
    ("pictures", &[], ["picture of weighbridge-V000022 (as it came)", "weighbridge-V000026 no_data"]),
    ("cameras", &[], ["weighbridge: 3 cameras, aligned", "weighbridge-V000025 cam-a "]),
    (
        "replay",
        &["yard.ndjson"],
        ["recording of yard-unit (Yard unit)", "weighbridge, 2026-12-03 07:00:00Z, from history"],
    ),
    ("save", &["2026-10-27", "x.ndjson.gz"], ["saved ", "4 visits (4 vehicles)"]),
    ("live_messages", &[], ["visit opened: forklift weighbridge-V000026", "visit updated: "]),
    ("wait_for", &[], ["weighbridge, 2026-12-03 06:57:00Z, live: 2 vehicles, 1 person", "on Scale"]),
    ("frames", &["cam-a"], ["2026-12-03T06:57:00.040Z v12 Semi + trailer(s)", "v12 Semi + trailer(s), p3 Person"]),
    ("errors", &[], ["several places: weighbridge, loading-yard, north-gate", ""]),
];

/// A unit for an example: one that reads live data gets most of it live.
fn unit_for(name: &str) -> FakeUnit {
    let builder = yard_builder().frames("cam-a", &frames()).stored_frames(15);
    let live = matches!(name, "live_messages" | "wait_for" | "watch" | "frames");
    if live { builder.stored(50).build() } else { builder.build() }
}

#[test]
fn examples_say_what_they_should() {
    for (name, args, words) in SAID {
        let _here = InFolder::new();
        let (printed, ended) = run(name, args, &unit_for(name));
        assert!(ended.is_ok(), "{name}: {ended:?}");
        for word in words {
            assert!(printed.contains(word), "{name}: {printed}");
        }
    }
}

#[test]
fn the_table_of_an_example() {
    let here = InFolder::new();
    run("history_to_csv", &["2026-12-03", "x.csv"], &yard_unit()).1.unwrap();
    let table = read(here.folder.path("x.csv"));
    let rows: Vec<Vec<&str>> = table.lines().map(|line| line.split(',').collect()).collect();
    assert_eq!(rows.len(), 13);
    assert_eq!((rows[0][6], rows[3][6], rows[3][7]), ("load_came", "\"50-75 % full\"", "\"empty\""));
    assert_eq!((rows[3][5], rows[3][9]), ("161.8", "true"));
}

#[test]
fn the_pictures_of_an_example() {
    let here = InFolder::new();
    run("pictures", &[], &yard_unit()).1.unwrap();
    assert!(here.folder.path("pictures/weighbridge-V000022.jpg").exists());
}

#[test]
fn the_recording_of_an_example() {
    let here = InFolder::new();
    let fake = yard_builder().stored(50).build();
    // it would wait for a minute of messages: the unit ends it
    fake.fail("live", Failure::new().status(403).code("forbidden"));
    let (_, ended) = run("record", &["x.ndjson", "60"], &fake);
    assert_eq!(error(ended).code, ErrorCode::Forbidden);
    assert_eq!(Replay::open(here.folder.path("x.ndjson")).unwrap().messages().len(), 0);
    let (printed, ended) = run("record", &["y.ndjson", "0"], &fake);
    assert!(ended.is_ok(), "{ended:?}");
    assert_eq!(printed, "saved 0 messages to y.ndjson\n");
}

#[test]
fn an_example_when_the_unit_does_not_answer() {
    let fake = FakeUnit::new();
    fake.disconnect("listPlaces", 4);
    assert_eq!(run("errors", &[], &fake).0, "the unit does not answer; try again later\n");
    fake.fail("listPlaces", Failure::new().status(403).code("forbidden"));
    assert_eq!(error(run("errors", &[], &fake).1).code, ErrorCode::Forbidden);
    assert_eq!(run("errors", &[], &fake).0, "weighbridge: no data yet\n");
}

#[test]
fn the_example_of_a_test_is_a_program_too() {
    assert_eq!(run("test_my_program", &[], &yard_unit()).0, "weighbridge-V000018\n");
}

#[test]
fn every_example_is_tested() {
    let mut tested: Vec<&str> = SAID.iter().map(|(name, ..)| *name).chain(["record", "test_my_program"]).collect();
    tested.sort_unstable();
    assert_eq!(examples().iter().map(|path| stem(path)).collect::<Vec<_>>(), tested);
}
