//! The replay vectors (SDK-DESIGN.md, 9.5): calls on a recording, by a `Replay` and by a `Yard` on a fake unit with the same
//! recording.

use pdigger_outdoors_sdk::testing::FakeUnit;
use pdigger_outdoors_sdk::{
    CountsQuery, EventsQuery, FollowQuery, NowQuery, PictureQuery, Replay, Result, VisitReport, VisitsQuery, Yard,
    blocking, read_recording,
};
use serde_json::{Value, json};

use crate::support::{Args, assert_same, fixture, items, load, yard_file, yard_of};

/// The calls of a vector, for a `Replay` and for a `blocking::Yard`.
macro_rules! ask {
    ($name:ident, $source:ty) => {
        fn $name(source: &$source, case: &Value) -> Value {
            let asked = || -> Result<Value> {
                let mut source = source.clone();
                if let Some(place) = case["place"].as_str() {
                    source = narrow::Narrow::to_place(&source, place)?;
                }
                if let Some(stream) = case["stream"].as_str() {
                    source = narrow::Narrow::to_stream(&source, stream)?;
                }
                let args = Args(&case["args"]);
                let place = args.text("place");
                let now = NowQuery { place: place.clone(), kind: args.text("kind") };
                let lines = |text: String| text.split('\n').map(str::to_owned).collect::<Vec<_>>();
                Ok(match case["call"].as_str().unwrap() {
                    "visits" => json!(ids(&source.visits(visits(&args))?)),
                    "follow" => {
                        let (kind, zone, since) = (args.text("kind"), args.text("zone"), args.when("since"));
                        let stream = args.text("stream");
                        let query = FollowQuery { place, stream, kind, zone, since, max_reconnects: None };
                        json!(ids(&source.follow(query).collect::<Result<Vec<_>>>()?))
                    }
                    "places" => json!(source.places()?.iter().map(|p| &p.id).collect::<Vec<_>>()),
                    "streams" => json!(source.streams()?.iter().map(|s| &s.id).collect::<Vec<_>>()),
                    "now" => json!(lines(source.now(now)?.describe())),
                    "at" => json!(lines(source.at(args.when("time").unwrap(), now)?.describe())),
                    "visit" => json!(lines(source.visit(&args.text("id").unwrap())?.describe())),
                    "alignment" => json!(lines(source.alignment(place.as_deref())?.describe())),
                    "events" => json!(lines(source.events(events(&args))?.describe())),
                    "counts" => json!(lines(source.counts(counts(&args))?.describe())),
                    "picture" => {
                        let query = PictureQuery { stream: args.text("stream"), ..PictureQuery::default() };
                        json!(lines(source.picture(query)?.describe()))
                    }
                    "summary" => json!(lines(narrow::Narrow::summary_text(&source)?)),
                    call => panic!("{call}"),
                })
            };
            asked().unwrap_or_else(|error| json!({"error": error.code.as_str(), "text": error.to_string()}))
        }
    };
}

ask!(ask_replay, Replay);
ask!(ask_yard, blocking::Yard);

/// Narrowing a replay may fail, narrowing a yard never does.
mod narrow {
    use pdigger_outdoors_sdk::{Replay, Result, blocking};

    pub trait Narrow: Sized {
        fn to_place(&self, place: &str) -> Result<Self>;
        fn to_stream(&self, stream: &str) -> Result<Self>;
        /// All visits in a few lines: only a recording is asked for them.
        fn summary_text(&self) -> Result<String>;
    }

    impl Narrow for Replay {
        fn to_place(&self, place: &str) -> Result<Self> {
            self.place(place)
        }

        fn to_stream(&self, stream: &str) -> Result<Self> {
            self.stream(stream)
        }

        fn summary_text(&self) -> Result<String> {
            Ok(self.summary()?.describe())
        }
    }

    impl Narrow for blocking::Yard {
        fn to_place(&self, place: &str) -> Result<Self> {
            Ok(self.place(place))
        }

        fn to_stream(&self, stream: &str) -> Result<Self> {
            Ok(self.stream(stream))
        }

        fn summary_text(&self) -> Result<String> {
            unreachable!("the vectors ask a unit for no summary")
        }
    }
}

fn ids(reports: &[VisitReport]) -> Vec<&str> {
    reports.iter().map(VisitReport::id).collect()
}

fn visits(args: &Args<'_>) -> VisitsQuery {
    VisitsQuery {
        place: args.text("place"),
        stream: args.text("stream"),
        kind: args.text("kind"),
        since: args.when("since"),
        until: args.when("until"),
        last: args.text("last"),
        day: args.text("day"),
        type_: args.text("type"),
        load: args.text("load"),
        zone: args.text("zone"),
        state: args.text("state"),
        complete: args.flag("complete"),
        min_s: args.number("min_s"),
        limit: args.whole("limit"),
    }
}

fn events(args: &Args<'_>) -> EventsQuery {
    EventsQuery {
        place: args.text("place"),
        stream: args.text("stream"),
        visit: args.text("visit"),
        kind: args.text("kind"),
        since: args.when("since"),
        until: args.when("until"),
        last: args.text("last"),
        day: args.text("day"),
        limit: args.whole("limit"),
    }
}

fn counts(args: &Args<'_>) -> CountsQuery {
    CountsQuery {
        place: args.text("place"),
        kind: args.text("kind"),
        zone: args.text("zone"),
        min_s: args.number("min_s"),
        since: args.when("since"),
        until: args.when("until"),
        last: args.text("last"),
        day: args.text("day"),
        bucket: args.text("bucket"),
    }
}

/// Of an error of the unit only the code is the same.
fn without_words(mut said: Value) -> Value {
    if let Some(error) = said.as_object_mut() {
        error.remove("text");
    }
    said
}

#[test]
fn calls_on_a_recording() {
    let cases = load("vectors/replay.json");
    let mut units = 0;
    for case in items(&cases) {
        let recording = fixture("recordings").join(case["recording"].as_str().unwrap());
        let what = case.to_string();
        assert_same(&ask_replay(&Replay::open(&recording).unwrap(), case), &case["expect"], &what);
        if case["call"] != "follow" && case["unit"] != false {
            let fake = FakeUnit::of(read_recording(&recording).unwrap());
            let yard = blocking::Yard::new(fake.options()).unwrap();
            assert_same(
                &without_words(ask_yard(&yard, case)),
                &without_words(case["expect"].clone()),
                &format!("a yard: {what}"),
            );
            units += 1;
        }
    }
    assert!((items(&cases).len(), units) >= (356, 225), "{units}");
}

/// The async yard asks and gives the same as the blocking one.
#[tokio::test]
async fn calls_of_the_async_yard() {
    let fake = crate::support::yard_unit();
    let yard: Yard = yard_of(&fake).place("weighbridge");
    let replay = Replay::of(crate::support::yard_recording()).place("weighbridge").unwrap();
    assert_eq!(yard.visits("weighbridge").await.unwrap().to_value(), replay.visits(()).unwrap().to_value());
    assert_eq!(yard.events(()).await.unwrap().to_value(), replay.events(()).unwrap().to_value());
    assert_eq!(yard.counts(()).await.unwrap(), replay.counts(()).unwrap());
    assert_eq!(yard.alignment(None).await.unwrap(), replay.alignment(None).unwrap());
    assert_eq!(
        yard.visit(crate::support::VISIT).await.unwrap().to_value(),
        replay.visit(crate::support::VISIT).unwrap().to_value()
    );
}

/// A state the unit does not know, and a shortest stay that is no number of seconds from 0 to 1e8, are refused in the
/// unit's words; the counts look at the shortest stay last.
#[test]
fn filters_that_the_unit_refuses_are_refused() {
    let replay = Replay::open(yard_file()).unwrap();
    let words = |result: Result<String>| {
        let error = result.unwrap_err();
        format!("{:?} {} {}", error.code, error.field.unwrap_or_default(), error.message)
    };
    let visits = |asked: VisitsQuery| words(replay.visits(asked).map(|v| v.len().to_string()));
    let counts = |asked: CountsQuery| words(replay.counts(asked).map(|c| c.describe()));
    let most = "min_s is a number of seconds from 0 to 1e+08";
    assert_eq!(
        visits(VisitsQuery::new().state("gone")),
        "InvalidParam state state is open, closed, merged, not 'gone'"
    );
    assert_eq!(visits(VisitsQuery::new().min_s(-1.0)), format!("InvalidParam min_s {most}, not '-1'"));
    assert_eq!(visits(VisitsQuery::new().min_s(2e8)), format!("InvalidParam min_s {most}, not '200000000'"));
    assert_eq!(counts(CountsQuery::new().min_s(-1.5)), format!("InvalidParam min_s {most}, not '-1.5'"));
    let both = CountsQuery::new().min_s(-1.0).bucket("week");
    assert_eq!(counts(both), "InvalidParam bucket bucket is hour or day, not 'week'");
    let closed = replay.visits(VisitsQuery::new().min_s(0.5).state("closed")).unwrap();
    assert!(!closed.is_empty());
    assert!(closed.iter().all(|report| report.state() == "closed"));
}

/// Printed, a replay names its file, or its address without what follows ? or #.
#[test]
fn a_replay_as_it_is_printed() {
    let replay = Replay::open(yard_file()).unwrap();
    assert_eq!(format!("{replay:?}"), format!("Replay({})", yard_file().display()));
}
