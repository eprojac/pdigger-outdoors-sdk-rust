# pDigger Outdoors SDK for Rust

Ask a yard unit what is in the yard now, and what was there before.

A yard unit is a small computer with one or more cameras. It sees vehicles and people, follows them, and keeps a record:
when each one came and left, where it stopped, how full it was. Several cameras that see the same place give one record.
It is a record of what the unit saw: a vehicle that it lost and found again can be in it as two visits.
This SDK reads that record. It needs Rust 1.88 or newer.

```sh
cargo add --git https://github.com/eprojac/pdigger-outdoors-sdk-rust --tag v0.1.0 pdigger-outdoors-sdk
```

It is not on crates.io: this takes version 0.1.0 from GitHub.

## First steps

```rust
use pdigger_outdoors_sdk::Result;
use pdigger_outdoors_sdk::blocking::Yard;

fn main() -> Result<()> {
    let yard = Yard::new(())?; // PDIGGER_OUTDOORS_URL, or http://outdoors-orin.local:8130
    println!("{}", yard.now("weighbridge")?.describe());
    println!("{}", yard.visit("weighbridge-V000017")?.describe());
    Ok(())
}
```

```text
weighbridge, 2026-12-03 07:00:00Z, live: 1 vehicle, 1 person
  semi-trailer weighbridge-V000027, standing for 7 min 38 s, on Scale, 25-50 % full, about 12 block trays, seen by cam-a and cam-b
  person weighbridge-P000005, standing for 50 s, seen by cam-b
semi-trailer weighbridge-V000017, 2026-12-03 05:31:20Z to 05:34:02Z (2 min 42 s), complete
  looks: white cab, silver body, 2 trailers
  load: 50-75 % full when it came, empty when it left (unloaded here, 81 % sure)
  stopped 1 min 58 s on Scale, whole vehicle on it
  on Queue for 7 s, no stop there
  crossed Barrier at 05:33:50Z (left to right)
  seen by 2 cameras: cam-a, cam-b
```

Every result says what it is in plain English (`describe()`) and as data (`to_value()`).

| Question | Call |
|---|---|
| What is there now? | `yard.now("weighbridge")` |
| What was there at 10:30? | `yard.at("2026-12-03T10:30:00Z", "weighbridge")` |
| Who came in the last two hours? | `yard.visits(VisitsQuery::new().last("2h"))` |
| Who came that day? | `yard.visits(VisitsQuery::new().day("2026-11-06"))` |
| Tell me of every visit as it ends | `for report in yard.follow(()) { ... }` |
| How many came and left, hour by hour? | `yard.counts(CountsQuery::new().day("2026-11-06"))` |
| What happened, event by event? | `yard.events(EventsQuery::new().last("1h"))` |
| Do the cameras agree? | `yard.alignment("weighbridge")` |
| Show me | `yard.picture("cam-a")` |
| Keep it in a file | `yard.save("friday.ndjson.gz", SaveQuery::new().day("2026-11-06"))` |

What a call can be told is in its query; `()` is an empty one. `yard.place("weighbridge")` and `yard.stream("cam-a")` have
the same calls, narrowed to one place or one camera.

These calls wait for their answer. In an async program use `pdigger_outdoors_sdk::Yard`: the same calls, with `.await`.

## Without a unit

A saved file answers the same questions.

```rust
use pdigger_outdoors_sdk::{Replay, VisitsQuery};

let replay = Replay::open("yard.ndjson")?;
println!("{}", replay.describe());
let trucks = VisitsQuery::new().place("weighbridge").type_("semi_trailer");
println!("{}", replay.visits(trucks)?.summary().describe());
```

```text
recording of yard-unit (Yard unit): 3 places, 6 streams, 72 messages, 19 visits, 2026-10-27 08:15:00Z to 2026-12-03 07:00:00Z
4 visits (4 vehicles), 2026-12-03 05:31:20Z to 06:52:00Z
3 finished (2 complete, 1 not complete), 1 still here
types: 4 semi-trailers
loads: 3 loaded, 1 not known
load changes: 1 unloaded here, 1 no change, 1 not known
stay: 4 min 50 s on average, 6 min 45 s at most (weighbridge-V000018)
stops: 4, 18 min 35 s in all (4 on Scale)
cameras: cam-a 4, cam-b 4, cam-c 1
places: weighbridge 4
not complete: 1 because its load could not be read
```

## Advanced mode

`OutdoorsClient` is the async client: live messages, frames, raw packets, recordings, and one method for each operation of
the API. An async program also needs tokio: `cargo add tokio --features macros,rt-multi-thread`.

<!-- stored=66 -->
```rust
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
```

```text
visit opened: forklift weighbridge-V000026, since 2026-12-03 06:40:00Z (1 s so far), still here
visit closed: forklift weighbridge-V000026, 2026-12-03 06:40:00Z to 06:40:59Z (1 min), complete
visit opened: semi-trailer weighbridge-V000027, since 2026-12-03 06:52:00Z (1 s so far), still here
visit opened: person weighbridge-P000005, since 2026-12-03 06:58:30Z (1 s so far), still here
visit closed: car weighbridge-V000021, 2026-12-03 06:05:00Z to 06:59:05Z (54 min 5 s), not complete
visit updated: person weighbridge-P000005, since 2026-12-03 06:58:30Z (1 min 25 s so far), still here
visit updated: semi-trailer weighbridge-V000027, since 2026-12-03 06:52:00Z (8 min so far), still here
```

When the connection breaks, it is opened again where it was: no message is missing and none comes twice.
When the unit itself no longer holds what came in between, a `gap` message says so.

## Tests without a unit

The feature `testing` has a unit that runs inside your tests: `cargo add --dev pdigger-outdoors-sdk --features testing`.

```rust
use pdigger_outdoors_sdk::blocking::Yard;
use pdigger_outdoors_sdk::testing::{FakeUnit, json, make_visit};

let fake = FakeUnit::new();
fake.close_visit(make_visit(json!({"type": "car"})));
let yard = Yard::new(fake.options())?;
assert_eq!(yard.visits(())?[0].type_(), Some("car"));
```

## See it

The crate `pdigger-outdoors-viz` draws what the SDK gives, with egui (it needs Rust 1.95 or newer):

- a camera's picture with the unit's boxes;
- the place from above and in 3-D;
- what happened;
- visit cards.

Its app `pdigger-outdoors-viewer` plays a recording or an hour of a unit's history, or follows a live place. Play, pause
and step through time; click a vehicle or a person to choose its visit. `make viewer` opens it on a recording.

![The viewer on the recording yard-synthetic at 06:57:00](docs/img/viewer-yard-synthetic.png)

## Read on

| Page | What |
|---|---|
| [Start here](docs/tutorials/00-start-here.md) | the unit, its words, the first call |
| [Simple mode](docs/tutorials/01-simple-mode.md) | every call of `Yard` |
| [Advanced mode](docs/tutorials/02-advanced-mode.md) | the async client |
| [Live and history](docs/tutorials/03-live-and-history.md) | none missing and none twice; files |
| [Several cameras](docs/tutorials/04-several-cameras.md) | one record from several views |
| [Views and the viewer](docs/viz.md) | the egui views of `pdigger-outdoors-viz` and `pdigger-outdoors-viewer` |
| [examples](crates/pdigger-outdoors-sdk/examples) | small programs to start from |
| [spec/SDK-DESIGN.md](spec/SDK-DESIGN.md) | the contract of all four languages |
| [TESTING.md](TESTING.md) | how it is tested |

Apache-2.0 licence. The same SDK exists in Python, TypeScript and Go, and writes the same words.
