// Made from the README, the tutorials and the examples (see docs.rs): `make pages` makes it again.
#![allow(clippy::items_after_test_module, clippy::type_complexity, unused_imports, unused_variables)]

/// Every piece of code: its name, and what runs it.
pub const PIECES: &[(&str, fn() -> pdigger_outdoors_sdk::Result<()>)] = &[
    ("readme_1", readme_1::run),
    ("readme_2", readme_2),
    ("readme_3", readme_3::run),
    ("readme_4", readme_4),
    ("start_here_1", start_here_1::run),
    ("start_here_2", start_here_2),
    ("simple_mode_1", simple_mode_1),
    ("simple_mode_2", simple_mode_2),
    ("simple_mode_3", simple_mode_3),
    ("simple_mode_4", simple_mode_4),
    ("simple_mode_5", simple_mode_5),
    ("simple_mode_6", simple_mode_6),
    ("simple_mode_7", simple_mode_7),
    ("simple_mode_8", simple_mode_8),
    ("simple_mode_9", simple_mode_9),
    ("simple_mode_10", simple_mode_10::run),
    ("advanced_mode_1", advanced_mode_1::run),
    ("advanced_mode_2", advanced_mode_2),
    ("advanced_mode_3", advanced_mode_3),
    ("advanced_mode_4", advanced_mode_4),
    ("advanced_mode_5", advanced_mode_5),
    ("advanced_mode_6", advanced_mode_6),
    ("live_and_history_1", live_and_history_1),
    ("live_and_history_2", live_and_history_2),
    ("live_and_history_3", live_and_history_3),
    ("live_and_history_4", live_and_history_4),
    ("live_and_history_5", live_and_history_5),
    ("several_cameras_1", several_cameras_1),
    ("several_cameras_2", several_cameras_2),
    ("several_cameras_3", several_cameras_3),
    ("several_cameras_4", several_cameras_4),
    ("several_cameras_5", several_cameras_5),
    ("cameras", cameras::run),
    ("counts", counts::run),
    ("errors", errors::run),
    ("follow", follow::run),
    ("frames", frames::run),
    ("history_to_csv", history_to_csv::run),
    ("live_messages", live_messages::run),
    ("pictures", pictures::run),
    ("quickstart", quickstart::run),
    ("record", record::run),
    ("replay", replay::run),
    ("save", save::run),
    ("test_my_program", test_my_program::run),
    ("wait_for", wait_for::run),
    ("watch", watch::run),
];

macro_rules! println {
    ($($arg:tt)*) => { crate::docs::print(&format!($($arg)*)) };
}

mod readme_1 {
    use pdigger_outdoors_sdk::Result;
    use pdigger_outdoors_sdk::blocking::Yard;

    fn main() -> Result<()> {
        let yard = Yard::new(())?; // PDIGGER_OUTDOORS_URL, or http://outdoors-orin.local:8130
        println!("{}", yard.now("weighbridge")?.describe());
        println!("{}", yard.visit("weighbridge-V000017")?.describe());
        Ok(())
    }

    pub fn run() -> pdigger_outdoors_sdk::Result<()> {
        main()
    }
}

fn readme_2() -> pdigger_outdoors_sdk::Result<()> {
    use pdigger_outdoors_sdk::Result;
    use pdigger_outdoors_sdk::blocking::Yard;
    let yard = Yard::new(())?; // PDIGGER_OUTDOORS_URL, or http://outdoors-orin.local:8130
    {
        use pdigger_outdoors_sdk::{Replay, VisitsQuery};

        let replay = Replay::open("yard.ndjson")?;
        println!("{}", replay.describe());
        let trucks = VisitsQuery::new().place("weighbridge").type_("semi_trailer");
        println!("{}", replay.visits(trucks)?.summary().describe());
        Ok(())
    }
}

mod readme_3 {
    use pdigger_outdoors_sdk::{LiveQuery, OutdoorsClient, Result};

    #[tokio::main]
    async fn main() -> Result<()> {
        let unit = OutdoorsClient::new(())?;
        let ask = LiveQuery::new().place("weighbridge").kinds(["visit", "event"]).since("-20m");
        let mut messages = unit.live(ask);
        while let Some(message) = messages.next().await {
            println!("{}", message?.describe());
        }
        Ok(())
    }

    pub fn run() -> pdigger_outdoors_sdk::Result<()> {
        main()
    }
}

fn readme_4() -> pdigger_outdoors_sdk::Result<()> {
    use pdigger_outdoors_sdk::Result;
    use pdigger_outdoors_sdk::blocking::Yard;
    let yard = Yard::new(())?; // PDIGGER_OUTDOORS_URL, or http://outdoors-orin.local:8130
    {
        use pdigger_outdoors_sdk::{Replay, VisitsQuery};
        let replay = Replay::open("yard.ndjson")?;
        {
            use pdigger_outdoors_sdk::{LiveQuery, OutdoorsClient, Result};
            let unit = OutdoorsClient::new(())?;
            {
                use pdigger_outdoors_sdk::blocking::Yard;
                use pdigger_outdoors_sdk::testing::{FakeUnit, json, make_visit};

                let fake = FakeUnit::new();
                fake.close_visit(make_visit(json!({"type": "car"})));
                let yard = Yard::new(fake.options())?;
                assert_eq!(yard.visits(())?[0].type_(), Some("car"));
                Ok(())
            }
        }
    }
}

mod start_here_1 {
    use pdigger_outdoors_sdk::Result;
    use pdigger_outdoors_sdk::blocking::Yard;

    fn main() -> Result<()> {
        let yard = Yard::new(())?;
        println!("{}", yard.about()?.describe());
        println!("{}", yard.places()?.describe());
        println!("{}", yard.streams()?.describe());
        Ok(())
    }

    pub fn run() -> pdigger_outdoors_sdk::Result<()> {
        main()
    }
}

fn start_here_2() -> pdigger_outdoors_sdk::Result<()> {
    use pdigger_outdoors_sdk::Result;
    use pdigger_outdoors_sdk::blocking::Yard;
    let yard = Yard::new(())?;
    {
        if let Err(error) = yard.visit("weighbridge-V999999") {
            println!("{}", error.code);
            println!("{error}");
        }
        Ok(())
    }
}

fn simple_mode_1() -> pdigger_outdoors_sdk::Result<()> {
    use pdigger_outdoors_sdk::blocking::Yard;

    let yard = Yard::new(())?;
    let now = yard.now("weighbridge")?;
    println!("{} {}", now.vehicles, now.people);
    println!("{}", yard.at("2026-12-03T05:33:20Z", "weighbridge")?.describe());
    Ok(())
}

fn simple_mode_2() -> pdigger_outdoors_sdk::Result<()> {
    use pdigger_outdoors_sdk::blocking::Yard;
    let yard = Yard::new(())?;
    {
        for now in yard.watch("weighbridge") {
            let now = now?;
            if now.people > 0 {
                println!("{}", now.describe());
                break;
            }
        }
        Ok(())
    }
}

fn simple_mode_3() -> pdigger_outdoors_sdk::Result<()> {
    use pdigger_outdoors_sdk::blocking::Yard;
    let yard = Yard::new(())?;
    {
        use pdigger_outdoors_sdk::VisitsQuery;

        let ask = VisitsQuery::new().place("weighbridge").last("75m").kind("all").limit(3);
        for report in yard.visits(ask)? {
            println!("{}", report.describe());
        }
        Ok(())
    }
}

fn simple_mode_4() -> pdigger_outdoors_sdk::Result<()> {
    use pdigger_outdoors_sdk::blocking::Yard;
    let yard = Yard::new(())?;
    {
        use pdigger_outdoors_sdk::VisitsQuery;
        {
            let report = yard.visit("weighbridge-V000017")?;
            println!("{}, {}, {:?}", report.noun(), report.start(), report.duration_s());
            println!("{:?} -> {:?}", report.load_came(), report.load_left());
            println!("{:?}, {:?}", report.load_change(), report.load_sure());
            println!("{:?}, {}, {:?}", report.cameras(), report.complete(), report.why());
            Ok(())
        }
    }
}

fn simple_mode_5() -> pdigger_outdoors_sdk::Result<()> {
    use pdigger_outdoors_sdk::blocking::Yard;
    let yard = Yard::new(())?;
    {
        use pdigger_outdoors_sdk::VisitsQuery;
        {
            for id in ["weighbridge-V000022", "weighbridge-V000019"] {
                let report = yard.visit(id)?;
                println!("{} {}", report.complete(), report.describe().lines().last().unwrap_or_default());
            }
            Ok(())
        }
    }
}

fn simple_mode_6() -> pdigger_outdoors_sdk::Result<()> {
    use pdigger_outdoors_sdk::blocking::Yard;
    let yard = Yard::new(())?;
    {
        use pdigger_outdoors_sdk::VisitsQuery;
        {
            println!("{}", yard.visits("weighbridge")?.summary().describe());
            Ok(())
        }
    }
}

fn simple_mode_7() -> pdigger_outdoors_sdk::Result<()> {
    use pdigger_outdoors_sdk::blocking::Yard;
    let yard = Yard::new(())?;
    {
        use pdigger_outdoors_sdk::VisitsQuery;
        {
            use pdigger_outdoors_sdk::{CountsQuery, EventsQuery};

            let ask = CountsQuery::new().place("weighbridge").since("2026-12-03T05:00:00Z").until("2026-12-03T07:00:00Z");
            println!("{}", yard.counts(ask)?.describe());
            let ask = EventsQuery::new().visit("weighbridge-V000017").limit(4);
            println!("{}", yard.events(ask)?.describe());
            Ok(())
        }
    }
}

fn simple_mode_8() -> pdigger_outdoors_sdk::Result<()> {
    use pdigger_outdoors_sdk::blocking::Yard;
    let yard = Yard::new(())?;
    {
        use pdigger_outdoors_sdk::VisitsQuery;
        {
            use pdigger_outdoors_sdk::{CountsQuery, EventsQuery};
            {
                let scale = yard.place("weighbridge");
                let roof = yard.stream("cam-c");
                println!("{} visits at the place, {} of them seen by cam-c", scale.visits(())?.len(), roof.visits(())?.len());
                Ok(())
            }
        }
    }
}

fn simple_mode_9() -> pdigger_outdoors_sdk::Result<()> {
    use pdigger_outdoors_sdk::blocking::Yard;
    let yard = Yard::new(())?;
    {
        use pdigger_outdoors_sdk::VisitsQuery;
        {
            use pdigger_outdoors_sdk::{CountsQuery, EventsQuery};
            {
                use pdigger_outdoors_sdk::{PictureQuery, SaveQuery};

                yard.picture("cam-a")?.save("now.jpg")?;
                yard.picture(PictureQuery::new().visit("weighbridge-V000017").when("arrived"))?.save("truck.jpg")?;
                println!("{}", yard.save("thursday.ndjson.gz", SaveQuery::new().day("2026-12-03"))?.describe());
                Ok(())
            }
        }
    }
}

mod simple_mode_10 {
    use pdigger_outdoors_sdk::{Result, Yard};

    #[tokio::main]
    async fn main() -> Result<()> {
        let yard = Yard::new(())?;
        println!("{}", yard.visits("north-gate").await?.describe());
        let mut nows = yard.watch("weighbridge");
        if let Some(now) = nows.next().await {
            println!("{}", now?.describe());
        }
        Ok(())
    }

    pub fn run() -> pdigger_outdoors_sdk::Result<()> {
        main()
    }
}

mod advanced_mode_1 {
    use pdigger_outdoors_sdk::{Message, OutdoorsClient, Result};

    #[tokio::main]
    async fn main() -> Result<()> {
        let unit = OutdoorsClient::new(())?;
        let mut messages = unit.live("weighbridge");
        while let Some(message) = messages.next().await {
            match message? {
                Message::Visit(m) => println!("{} {}", m.change.unwrap_or_default(), m.visit.id),
                Message::Event(m) => println!("{} {}", m.event.kind, m.event.visit.as_deref().unwrap_or_default()),
                Message::Now(m) => println!("{} vehicles, {} people", m.now.vehicles, m.now.people),
                _ => {}
            }
        }
        Ok(())
    }

    pub fn run() -> pdigger_outdoors_sdk::Result<()> {
        main()
    }
}

fn advanced_mode_2() -> pdigger_outdoors_sdk::Result<()> {
    crate::docs::block_on(async {
        use pdigger_outdoors_sdk::{Message, OutdoorsClient, Result};
        let unit = OutdoorsClient::new(())?;
        {
            use std::time::Duration;

            use pdigger_outdoors_sdk::WaitQuery;

            let ask = WaitQuery::new().place("weighbridge").timeout(Duration::from_secs(60));
            println!("{}", unit.wait_for("left", ask).await?.describe());
            Ok(())
        }
    })
}

fn advanced_mode_3() -> pdigger_outdoors_sdk::Result<()> {
    crate::docs::block_on(async {
        use pdigger_outdoors_sdk::{Message, OutdoorsClient, Result};
        let unit = OutdoorsClient::new(())?;
        {
            use std::time::Duration;
            use pdigger_outdoors_sdk::WaitQuery;
            {
                use pdigger_outdoors_sdk::{FramesQuery, PacketsQuery};

                let mut frames = unit.streams.frames("cam-a", FramesQuery::new().since("2026-12-03T06:57:00Z").every(1.0));
                while let Some(frame) = frames.next().await {
                    let frame = frame?;
                    let seen: Vec<&str> = frame.objects.iter().filter_map(|o| o.label.as_deref()).collect();
                    println!("{} {} {}", frame.g, frame.time, seen.join(", "));
                    if frame.g > 26350 {
                        break;
                    }
                }
                let mut packets = unit.streams.packets("cam-a", PacketsQuery::new().since("2026-12-03T06:57:03.5Z"));
                if let Some(packet) = packets.next().await {
                    let packet = packet?;
                    println!("{} {}", packet["schema"], packet["g"]);
                }
                Ok(())
            }
        }
    })
}

fn advanced_mode_4() -> pdigger_outdoors_sdk::Result<()> {
    crate::docs::block_on(async {
        use pdigger_outdoors_sdk::{Message, OutdoorsClient, Result};
        let unit = OutdoorsClient::new(())?;
        {
            use std::time::Duration;
            use pdigger_outdoors_sdk::WaitQuery;
            {
                use pdigger_outdoors_sdk::{FramesQuery, PacketsQuery};
                {
                    use pdigger_outdoors_sdk::VisitPages;
                    use pdigger_outdoors_sdk::api::ListVisits;

                    let page = unit.api.list_visits(ListVisits::new().place("weighbridge").kind("vehicle").limit(2)).await?;
                    println!("{} visits, more: {}", page.items.len(), page.next.is_some());
                    let mut visits = unit.visits(VisitPages::new().place("weighbridge").complete(true).limit(2)); // all pages
                    while let Some(visit) = visits.next().await {
                        let visit = visit?;
                        println!("{} {:?} {:?}", visit.id, visit.type_, visit.duration_s);
                    }
                    let path = unit.path("weighbridge-V000017", ()).await?;
                    for point in &path.points {
                        println!("{} {:?} {:?}", point.time, point.x, point.y);
                    }
                    Ok(())
                }
            }
        }
    })
}

fn advanced_mode_5() -> pdigger_outdoors_sdk::Result<()> {
    crate::docs::block_on(async {
        use pdigger_outdoors_sdk::{Message, OutdoorsClient, Result};
        let unit = OutdoorsClient::new(())?;
        {
            use std::time::Duration;
            use pdigger_outdoors_sdk::WaitQuery;
            {
                use pdigger_outdoors_sdk::{FramesQuery, PacketsQuery};
                {
                    use pdigger_outdoors_sdk::VisitPages;
                    use pdigger_outdoors_sdk::api::ListVisits;
                    {
                        use pdigger_outdoors_sdk::RecordQuery;

                        let saved = unit.record("live.ndjson", RecordQuery::new().messages(5).since("-1h")).await?;
                        println!("{}", saved.describe());
                        Ok(())
                    }
                }
            }
        }
    })
}

fn advanced_mode_6() -> pdigger_outdoors_sdk::Result<()> {
    crate::docs::block_on(async {
        use pdigger_outdoors_sdk::{Message, OutdoorsClient, Result};
        let unit = OutdoorsClient::new(())?;
        {
            use std::time::Duration;
            use pdigger_outdoors_sdk::WaitQuery;
            {
                use pdigger_outdoors_sdk::{FramesQuery, PacketsQuery};
                {
                    use pdigger_outdoors_sdk::VisitPages;
                    use pdigger_outdoors_sdk::api::ListVisits;
                    {
                        use pdigger_outdoors_sdk::RecordQuery;
                        {
                            let (scale, gate) = tokio::join!(unit.api.get_now("weighbridge", ()), unit.api.get_now("north-gate", ()));
                            println!("{} {}", scale?.vehicles, gate?.vehicles);
                            Ok(())
                        }
                    }
                }
            }
        }
    })
}

fn live_and_history_1() -> pdigger_outdoors_sdk::Result<()> {
    use pdigger_outdoors_sdk::FollowQuery;
    use pdigger_outdoors_sdk::blocking::Yard;

    let yard = Yard::new(())?;
    for report in yard.follow(FollowQuery::new().place("weighbridge").since("-30m")) {
        println!("{}", report?.describe().lines().next().unwrap_or_default());
    }
    Ok(())
}

fn live_and_history_2() -> pdigger_outdoors_sdk::Result<()> {
    use pdigger_outdoors_sdk::FollowQuery;
    use pdigger_outdoors_sdk::blocking::Yard;
    let yard = Yard::new(())?;
    {
        println!("{}", yard.at("2026-12-03T05:33:20Z", "weighbridge")?.describe());
        Ok(())
    }
}

fn live_and_history_3() -> pdigger_outdoors_sdk::Result<()> {
    use pdigger_outdoors_sdk::FollowQuery;
    use pdigger_outdoors_sdk::blocking::Yard;
    let yard = Yard::new(())?;
    {
        use pdigger_outdoors_sdk::VisitsQuery;

        let stream = yard.stream("yard-a");
        println!("{}", stream.streams()?.describe());
        println!("{}", stream.visits(VisitsQuery::new().day("2026-10-27").limit(1))?.describe());
        Ok(())
    }
}

fn live_and_history_4() -> pdigger_outdoors_sdk::Result<()> {
    use pdigger_outdoors_sdk::FollowQuery;
    use pdigger_outdoors_sdk::blocking::Yard;
    let yard = Yard::new(())?;
    {
        use pdigger_outdoors_sdk::VisitsQuery;
        {
            println!("{}", yard.save("weighbridge.ndjson.gz", "weighbridge")?.describe());
            Ok(())
        }
    }
}

fn live_and_history_5() -> pdigger_outdoors_sdk::Result<()> {
    use pdigger_outdoors_sdk::FollowQuery;
    use pdigger_outdoors_sdk::blocking::Yard;
    let yard = Yard::new(())?;
    {
        use pdigger_outdoors_sdk::VisitsQuery;
        {
            use pdigger_outdoors_sdk::{CountsQuery, Replay};

            let replay = Replay::open("weighbridge.ndjson.gz")?;
            println!("{}", replay.now(())?.describe());
            println!("{}", replay.counts(CountsQuery::new().bucket("day"))?.describe());
            Ok(())
        }
    }
}

fn several_cameras_1() -> pdigger_outdoors_sdk::Result<()> {
    use pdigger_outdoors_sdk::blocking::Yard;

    let yard = Yard::new(())?;
    let alignment = yard.alignment("weighbridge")?;
    println!("{}", alignment.state);
    println!("{}", alignment.describe());
    Ok(())
}

fn several_cameras_2() -> pdigger_outdoors_sdk::Result<()> {
    use pdigger_outdoors_sdk::blocking::Yard;
    let yard = Yard::new(())?;
    {
        for member in &yard.alignment("weighbridge")?.streams {
            let apart = member.disagreement.as_ref().and_then(|d| d.after);
            println!("{} {:?} {:?} {:?}", member.stream, member.role, member.state, apart);
        }
        Ok(())
    }
}

fn several_cameras_3() -> pdigger_outdoors_sdk::Result<()> {
    use pdigger_outdoors_sdk::blocking::Yard;
    let yard = Yard::new(())?;
    {
        use pdigger_outdoors_sdk::VisitsQuery;

        let report = yard.visit("weighbridge-V000017")?;
        for view in &report.visit.cameras {
            println!("{} {:?}", view.stream, view.share);
        }
        println!("{}", yard.visits(VisitsQuery::new().stream("cam-c").complete(true))?.describe());
        Ok(())
    }
}

fn several_cameras_4() -> pdigger_outdoors_sdk::Result<()> {
    use pdigger_outdoors_sdk::blocking::Yard;
    let yard = Yard::new(())?;
    {
        use pdigger_outdoors_sdk::VisitsQuery;
        {
            for report in yard.visits("weighbridge")?.iter().filter(|report| !report.doubts().is_empty()) {
                let codes: Vec<&str> = report.doubts().iter().map(|d| d.code.as_str()).collect();
                println!("{} {} {}", report.id(), report.complete(), codes.join(", "));
            }
            Ok(())
        }
    }
}

fn several_cameras_5() -> pdigger_outdoors_sdk::Result<()> {
    use pdigger_outdoors_sdk::blocking::Yard;
    let yard = Yard::new(())?;
    {
        use pdigger_outdoors_sdk::VisitsQuery;
        {
            use pdigger_outdoors_sdk::EventsQuery;

            println!("{}", yard.events(EventsQuery::new().kind("aligned"))?.describe());
            Ok(())
        }
    }
}

mod cameras {

    use pdigger_outdoors_sdk::blocking::Yard;
    use pdigger_outdoors_sdk::{Result, VisitsQuery};

    fn main() -> Result<()> {
        let yard = Yard::new(())?;
        for place in yard.places()? {
            println!("{}", yard.alignment(place.id.as_str())?.describe());
        }
        for report in yard.visits(VisitsQuery::new().last("1h"))? {
            let shares = report.visit.cameras.iter().filter_map(|c| Some((&c.stream, c.share? * 100.0)));
            let shares: Vec<String> = shares.map(|(stream, share)| format!("{stream} {share:.0} %")).collect();
            println!("{} {}", report.id(), shares.join(", "));
        }
        Ok(())
    }

    pub fn run() -> pdigger_outdoors_sdk::Result<()> {
        main()
    }
}

mod counts {

    use pdigger_outdoors_sdk::blocking::Yard;
    use pdigger_outdoors_sdk::{CountsQuery, Result, VisitsQuery};

    fn main() -> Result<()> {
        let yard = Yard::new(())?;
        println!("{}", yard.counts(CountsQuery::new().last("2d"))?.describe());
        println!("{}", yard.visits(VisitsQuery::new().last("2d"))?.summary().describe());
        Ok(())
    }

    pub fn run() -> pdigger_outdoors_sdk::Result<()> {
        main()
    }
}

mod errors {

    use pdigger_outdoors_sdk::blocking::Yard;
    use pdigger_outdoors_sdk::{ErrorCode, Result};

    fn main() -> Result<()> {
        let yard = Yard::new(())?;
        match yard.now(()) {
            Ok(now) => println!("{}", now.describe()),
            Err(error) => match error.code {
                ErrorCode::WhichPlace => {
                    let places: Vec<String> = yard.places()?.into_iter().map(|p| p.id).collect();
                    println!("several places: {}", places.join(", "));
                }
                ErrorCode::Transport | ErrorCode::NotReady => println!("the unit does not answer; try again later"),
                _ => return Err(error),
            },
        }
        Ok(())
    }

    pub fn run() -> pdigger_outdoors_sdk::Result<()> {
        main()
    }
}

mod follow {

    use pdigger_outdoors_sdk::blocking::Yard;
    use pdigger_outdoors_sdk::{FollowQuery, Result};

    fn main() -> Result<()> {
        let yard = Yard::new(())?;
        let place = crate::docs::args().nth(1);
        for report in yard.follow(FollowQuery { place, ..FollowQuery::new().kind("all").since("-1h") }) {
            println!("{}", report?.describe());
        }
        Ok(())
    }

    pub fn run() -> pdigger_outdoors_sdk::Result<()> {
        main()
    }
}

mod frames {

    use pdigger_outdoors_sdk::{FramesQuery, OutdoorsClient, Result};

    #[tokio::main]
    async fn main() -> Result<()> {
        let unit = OutdoorsClient::new(())?;
        let stream = crate::docs::args().nth(1).unwrap_or("cam-a".to_owned());
        let mut frames = unit.streams.frames(&stream, FramesQuery::new().since("-1m").every(1.0));
        while let Some(frame) = frames.next().await {
            let frame = frame?;
            let seen = frame.objects.iter().map(|o| format!("{} {}", o.id, o.label.as_deref().unwrap_or("object")));
            println!("{} {}", frame.time, seen.collect::<Vec<_>>().join(", "));
        }
        Ok(())
    }

    pub fn run() -> pdigger_outdoors_sdk::Result<()> {
        main()
    }
}

mod history_to_csv {

    use pdigger_outdoors_sdk::blocking::Yard;
    use pdigger_outdoors_sdk::serde_json::Value;
    use pdigger_outdoors_sdk::{Result, VisitsQuery};

    const COLUMNS: [&str; 10] =
        ["id", "place", "noun", "start", "end", "duration_s", "load_came", "load_left", "load_change", "complete"];

    /// A cell of the table: text in quotes, nothing for null.
    fn cell(value: &Value) -> String {
        match value {
            Value::Null => String::new(),
            Value::String(text) => format!("\"{}\"", text.replace('"', "\"\"")),
            other => other.to_string(),
        }
    }

    fn main() -> Result<()> {
        let mut args = crate::docs::args().skip(1);
        let day = args.next().unwrap_or("2026-11-06".to_owned());
        let path = args.next().unwrap_or("visits.csv".to_owned());
        let visits = Yard::new(())?.visits(VisitsQuery::new().day(day))?;
        let mut table = format!("{}\n", COLUMNS.join(","));
        for report in &visits {
            let row = report.to_value();
            table += &COLUMNS.map(|column| cell(&row[column])).join(",");
            table.push('\n');
        }
        std::fs::write(&path, table)?;
        println!("{} visits in {path}", visits.len());
        Ok(())
    }

    pub fn run() -> pdigger_outdoors_sdk::Result<()> {
        main()
    }
}

mod live_messages {

    use pdigger_outdoors_sdk::{LiveQuery, OutdoorsClient, Result};

    #[tokio::main]
    async fn main() -> Result<()> {
        let unit = OutdoorsClient::new(())?;
        let mut messages = unit.live(LiveQuery::new().kinds(["visit", "event", "alignment", "stream"]));
        while let Some(message) = messages.next().await {
            println!("{}", message?.describe());
        }
        Ok(())
    }

    pub fn run() -> pdigger_outdoors_sdk::Result<()> {
        main()
    }
}

mod pictures {

    use std::path::Path;

    use pdigger_outdoors_sdk::blocking::Yard;
    use pdigger_outdoors_sdk::{PictureQuery, Result, VisitsQuery};

    fn main() -> Result<()> {
        let folder = crate::docs::args().nth(1).unwrap_or("pictures".to_owned());
        std::fs::create_dir_all(&folder)?;
        let yard = Yard::new(())?;
        for report in yard.visits(VisitsQuery::new().last("1h"))? {
            match yard.picture(PictureQuery::new().visit(report.id()).when("arrived")) {
                Ok(picture) => {
                    picture.save(Path::new(&folder).join(format!("{}.jpg", report.id())))?;
                    println!("{}", picture.describe());
                }
                Err(error) => println!("{} {}", report.id(), error.code),
            }
        }
        Ok(())
    }

    pub fn run() -> pdigger_outdoors_sdk::Result<()> {
        main()
    }
}

mod quickstart {

    use pdigger_outdoors_sdk::blocking::Yard;
    use pdigger_outdoors_sdk::{Result, VisitsQuery};

    fn main() -> Result<()> {
        let yard = Yard::new(())?;
        for place in yard.places()? {
            println!("{}", yard.now(place.id.as_str())?.describe());
        }
        println!("{}", yard.visits(VisitsQuery::new().last("2h"))?.describe());
        Ok(())
    }

    pub fn run() -> pdigger_outdoors_sdk::Result<()> {
        main()
    }
}

mod record {

    use std::time::Duration;

    use pdigger_outdoors_sdk::{OutdoorsClient, RecordQuery, Result};

    #[tokio::main]
    async fn main() -> Result<()> {
        let mut args = crate::docs::args().skip(1);
        let path = args.next().unwrap_or("live.ndjson.gz".to_owned());
        let seconds = args.next().and_then(|text| text.parse().ok()).unwrap_or(60.0);
        let unit = OutdoorsClient::new(())?;
        let saved = unit.record(path, RecordQuery::new().seconds(Duration::from_secs_f64(seconds))).await?;
        println!("{}", saved.describe());
        Ok(())
    }

    pub fn run() -> pdigger_outdoors_sdk::Result<()> {
        main()
    }
}

mod replay {

    use pdigger_outdoors_sdk::{Replay, Result};

    fn main() -> Result<()> {
        let replay = Replay::open(crate::docs::args().nth(1).unwrap_or("yard.ndjson.gz".to_owned()))?;
        println!("{}", replay.describe());
        println!("{}", replay.summary()?.describe());
        for place in replay.places()? {
            println!("{}", replay.now(place.id.as_str())?.describe());
        }
        Ok(())
    }

    pub fn run() -> pdigger_outdoors_sdk::Result<()> {
        main()
    }
}

mod save {

    use pdigger_outdoors_sdk::blocking::Yard;
    use pdigger_outdoors_sdk::{Replay, Result, SaveQuery};

    fn main() -> Result<()> {
        let mut args = crate::docs::args().skip(1);
        let day = args.next().unwrap_or("2026-11-06".to_owned());
        let path = args.next().unwrap_or("day.ndjson.gz".to_owned());
        println!("{}", Yard::new(())?.save(&path, SaveQuery::new().day(day))?.describe());
        println!("{}", Replay::open(&path)?.summary()?.describe());
        Ok(())
    }

    pub fn run() -> pdigger_outdoors_sdk::Result<()> {
        main()
    }
}

mod test_my_program {

    use pdigger_outdoors_sdk::blocking::Yard;
    use pdigger_outdoors_sdk::{Result, VisitsQuery};

    /// The program to test.
    fn trucks_that_left_loaded(yard: &Yard) -> Result<Vec<String>> {
        let trucks = yard.visits(VisitsQuery::new().last("2h").type_("semi_trailer"))?;
        let loaded = trucks.iter().filter(|report| report.load_left().is_some_and(|load| load != "empty"));
        Ok(loaded.map(|report| report.id().to_owned()).collect())
    }

    fn main() -> Result<()> {
        println!("{}", trucks_that_left_loaded(&Yard::new(())?)?.join(", "));
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        use pdigger_outdoors_sdk::testing::{Failure, FakeUnit, json, make_visit};

        use super::*;

        #[test]
        fn only_those_that_left_loaded() -> Result<()> {
            let fake = FakeUnit::new();
            let load = json!({"state": "loaded", "band": [75, 100]});
            let left = json!({"time": "2026-12-03T05:34:02.000Z", "seen": true, "load": load});
            fake.close_visit(make_visit(json!({"id": "weighbridge-V000001", "left": left})));
            fake.close_visit(make_visit(json!({"id": "weighbridge-V000002"})));
            fake.fail("listVisits", Failure::new().retry_ms(500)); // the unit is starting: the SDK tries again
            let yard = Yard::new(fake.options())?;
            assert_eq!(trucks_that_left_loaded(&yard)?, ["weighbridge-V000001"]);
            assert_eq!(fake.slept().len(), 1); // it waited once (and the test did not have to)
            Ok(())
        }
    }

    pub fn run() -> pdigger_outdoors_sdk::Result<()> {
        main()
    }
}

mod wait_for {

    use std::time::Duration;

    use pdigger_outdoors_sdk::{Message, OutdoorsClient, Result, WaitQuery, What, YardObject};

    fn stands_on_the_scale(object: &YardObject) -> bool {
        let standing = object.state.as_deref() == Some("standing");
        object.kind.as_deref() == Some("vehicle") && standing && object.zones.iter().any(|zone| zone == "scale")
    }

    fn fits(message: &Message) -> bool {
        matches!(message, Message::Now(m) if m.now.objects.iter().any(stands_on_the_scale))
    }

    #[tokio::main]
    async fn main() -> Result<()> {
        let unit = OutdoorsClient::new(())?;
        let ask = WaitQuery::new().kinds("now").timeout(Duration::from_secs(3600));
        if let Message::Now(m) = unit.wait_for(What::fits(fits), ask).await? {
            println!("{}", m.now.describe());
        }
        Ok(())
    }

    pub fn run() -> pdigger_outdoors_sdk::Result<()> {
        main()
    }
}

mod watch {

    use pdigger_outdoors_sdk::Result;
    use pdigger_outdoors_sdk::blocking::Yard;

    fn main() -> Result<()> {
        let yard = Yard::new(())?;
        let place = crate::docs::args().nth(1).unwrap_or("weighbridge".to_owned());
        let mut shown = String::new();
        for now in yard.watch(place.as_str()) {
            let text = now?.describe();
            let objects: String = text.lines().skip(1).collect();
            if objects != shown {
                shown = objects;
                println!("{text}");
            }
        }
        Ok(())
    }

    pub fn run() -> pdigger_outdoors_sdk::Result<()> {
        main()
    }
}
