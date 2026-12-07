# Advanced mode

`OutdoorsClient` is for async programs. Use it for live messages, single cameras, raw data and recordings, or when you do
several things at once. The program needs tokio too: `cargo add tokio --features macros,rt-multi-thread`.

## Live messages

<!-- stored=63 -->
```rust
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
```

```text
2 vehicles, 0 people
2 vehicles, 1 people
1 vehicles, 0 people
0 vehicles, 0 people
opened weighbridge-P000005
1 vehicles, 0 people
closed weighbridge-V000021
updated weighbridge-P000005
updated weighbridge-V000027
1 vehicles, 1 people
```

| Message | When |
|---|---|
| `Message::Visit` | a visit opened, changed, closed, or turned out to be part of another |
| `Message::Event` | something happened |
| `Message::Alignment` | the cameras of a place fit together differently |
| `Message::Stream` | a stream came up, went down or changed |
| `Message::Now` | the newest picture of a place, about every second |
| `Message::Gap` | the unit no longer holds messages you asked for |

`LiveQuery` can also say the `stream`, the `kinds`, `since` (stored messages from then on come first) and `last_id` (the
number of the last message you have). When the connection ends, it is opened again where it was. It closes when you drop
the stream.

The other pieces of code on this page go into a function like this `main`.

## Wait for something

<!-- stored=20 -->
```rust
use std::time::Duration;

use pdigger_outdoors_sdk::WaitQuery;

let ask = WaitQuery::new().place("weighbridge").timeout(Duration::from_secs(60));
println!("{}", unit.wait_for("left", ask).await?.describe());
```

```text
2026-12-03 05:34:02Z weighbridge-V000017 left after 2 min 42 s
```

`wait_for` takes a kind of event, a kind of message, or `What::fits` with a function that says whether a message fits.

## One camera

```rust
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
```

```text
26341 2026-12-03T06:57:00.040Z Semi + trailer(s)
26346 2026-12-03T06:57:01.040Z Semi + trailer(s)
26351 2026-12-03T06:57:02.040Z Semi + trailer(s), Person
"om1l1" 26359
```

Stored frames come first, then the live ones. When the connection breaks, the frames in between are read from the
unit's history.

## Every operation

`unit.api` has one method for each operation of the unit's API, with typed results:

```rust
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
```

```text
2 visits, more: true
weighbridge-V000017 Some("semi_trailer") Some(161.8)
weighbridge-P000003 Some("human") Some(64.4)
2026-12-03T05:31:20.250Z Some(0.0) Some(0.0)
2026-12-03T05:34:02.050Z Some(1.0) Some(0.0)
```

Every object keeps what the unit sent: `to_value()`, with fields this SDK does not know.

## Record

```rust
use pdigger_outdoors_sdk::RecordQuery;

let saved = unit.record("live.ndjson", RecordQuery::new().messages(5).since("-1h")).await?;
println!("{}", saved.describe());
```

```text
saved 5 messages to live.ndjson (now 3, event 1, visit 1)
```

`RecordQuery::new().seconds(Duration::from_secs(60))` records for a minute. Unlike `save`, it keeps the `now` pictures
too.

## Several things at once

```rust
let (scale, gate) = tokio::join!(unit.api.get_now("weighbridge", ()), unit.api.get_now("north-gate", ()));
println!("{} {}", scale?.vehicles, gate?.vehicles);
```

```text
1 0
```

Options of both clients: `ClientOptions` with `url`, `token` (a bearer token), `timeout`, `stream_timeout`, `retries`,
`header`, `transport`.

Next: [live and history](03-live-and-history.md).
