# Several cameras

When several cameras see the same place, the unit ties them together by itself: it finds objects that two cameras see at
once and learns from them how the views fit, in space and in time. A truck that three cameras see at once is one visit.
A truck that all of them lose, or that they cannot tell from another one, can be told as two visits. Counts are then too
high.

## Do they agree?

```rust
use pdigger_outdoors_sdk::blocking::Yard;

let yard = Yard::new(())?;
let alignment = yard.alignment("weighbridge")?;
println!("{}", alignment.state);
println!("{}", alignment.describe());
```

```text
aligned
weighbridge: 3 cameras, aligned, measured against cam-a
  cam-b: aligned, typically 0.60 m apart (1.30 m before), 9 in 10 under 1.40 m, clock -0.14 s, 9 shared objects in 5 min 10 s
  cam-c: still learning, typically 2.35 m apart, clock difference not measurable, 1 shared object in 8 s
```

| State | Meaning |
|---|---|
| `single` | one camera, nothing to align |
| `learning` | the unit has not seen enough shared objects yet |
| `aligned` | the cameras agree |
| `weak` | they agree only roughly |
| `failed` | they do not agree, and the unit does not join them |
| `off` | this stream is not being aligned |

"Typically 0.60 m apart" is how far apart two cameras place the same object. `not measurable` for the clock means that
the traffic did not allow to tell a time difference from a shift in space.

```rust
for member in &yard.alignment("weighbridge")?.streams {
    let apart = member.disagreement.as_ref().and_then(|d| d.after);
    println!("{} {:?} {:?} {:?}", member.stream, member.role, member.state, apart);
}
```

```text
cam-a Some("reference") Some("aligned") None
cam-b Some("member") Some("aligned") Some(0.6)
cam-c Some("member") Some("learning") Some(2.345)
```

## Who saw a visit?

```rust
use pdigger_outdoors_sdk::VisitsQuery;

let report = yard.visit("weighbridge-V000017")?;
for view in &report.visit.cameras {
    println!("{} {:?}", view.stream, view.share);
}
println!("{}", yard.visits(VisitsQuery::new().stream("cam-c").complete(true))?.describe());
```

```text
cam-a Some(0.97)
cam-b Some(0.93)
semi-trailer weighbridge-V000018, 2026-12-03 05:40:10Z to 05:46:55Z (6 min 45 s), complete
  looks: red cab, 1 trailer
  load: 75-100 % full (no change, 90 % sure)
  stopped 5 min 29 s on Scale, not the whole vehicle on it
  crossed Barrier at 05:46:33Z (left to right)
  seen by 3 cameras: cam-a, cam-b, cam-c
```

`share` is the part of the visit that this camera saw.

## What several cameras change in a report

| Code | Meaning | |
|---|---|---|
| `alignment` | a camera that saw it did not fit the others | a doubt: the visit is not complete |
| `mixed` | a track in it may have changed over to something else | a doubt |
| `split` | it and another one were told as one for a while | a doubt |
| `same_spot` | another visit was in the same spot at the same time: the two may be one | a doubt |
| `one_camera` | only one camera saw it where two should | a note |
| `merged` | two objects turned out to be one | a note |
| `stitched` | two stretches were joined by place and look | a note |
| `pieces` | near the camera it was boxed in pieces, and the pieces were joined to it | a note |

```rust
for report in yard.visits("weighbridge")?.iter().filter(|report| !report.doubts().is_empty()) {
    let codes: Vec<&str> = report.doubts().iter().map(|d| d.code.as_str()).collect();
    println!("{} {} {}", report.id(), report.complete(), codes.join(", "));
}
```

```text
weighbridge-V000019 true one_camera
weighbridge-V000021 false first_seen_inside, type_not_sure, gap, stitched
weighbridge-V000022 false alignment, lost_inside
weighbridge-V000023 false type_not_sure, stream_ended
weighbridge-V000025 false merged, load_not_sure
weighbridge-V000027 false alignment, still_here
```

## When the alignment changes

<!-- stored=20 -->
```rust
use pdigger_outdoors_sdk::EventsQuery;

println!("{}", yard.events(EventsQuery::new().kind("aligned"))?.describe());
```

```text
2026-12-03 05:20:00Z weighbridge: cameras aligned
```

In advanced mode, `unit.live(LiveQuery::new().kinds("alignment"))` tells of every change as it happens.
