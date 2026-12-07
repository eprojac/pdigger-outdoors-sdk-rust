# Views and the viewer

The crate `pdigger-outdoors-viz` draws what the SDK gives, with egui 0.37:

- a camera's picture with the unit's boxes;
- the place from above;
- the place in 3-D;
- what happened;
- visit cards.

The app `pdigger-outdoors-viewer` puts them all in one window.

The views paint with egui's painter, so they draw without a window too. That is how the tests look at them, and how the
pictures on this page are made (`make pictures`).

They have the Craft look of the pDigger Factory SDK's viewer: the theme, the buttons and the panel layout of storytold's
TextureCraft and craft-libs, vendored under MIT or Apache-2.0 ([notices](../NOTICE)).

The crate needs Rust 1.95 or newer (egui 0.37); the SDK alone needs 1.88. It is not on crates.io: use
`cargo add --git https://github.com/eprojac/pdigger-outdoors-sdk-rust --tag v0.1.0 pdigger-outdoors-viz`, and `cargo add egui@0.37` to write views of your own.

## The viewer

![The viewer on yard-synthetic at 06:57:00](img/viewer-yard-synthetic.png)

The pictures on this page come from the recording `fixtures/recordings/yard-synthetic.ndjson` at 06:57:00. A semi-trailer
(visit `weighbridge-V000027`) stands on the scale, and the viewer has it chosen. A recording has no pictures, so the
camera's boxes are drawn on the slate.

Run it from this folder in one of three ways:

- `make viewer`;
- `cargo run -p pdigger-outdoors-viz --release --bin pdigger-outdoors-viewer -- fixtures/recordings/yard-synthetic.ndjson`;
- install it with `cargo install --locked --path crates/pdigger-outdoors-viz`, then run `pdigger-outdoors-viewer`.

`pdigger-outdoors-viewer [INPUT] [--place PLACE] [--camera STREAM] [--at TIME] [--visit VISIT] [--focus ID,ID] [--area X0,Y0,X1,Y1] [--view dashboard|map|3d] [--preset three|top] [--mode advanced|simple] [--blocks PIXELS]`

| Input | What the viewer does |
|---|---|
| a recording, `yard.ndjson` or `yard.ndjson.gz` | reads it all, then plays it (a `Replay`) |
| a recording at an address, `https://example.com/yard.ndjson.gz` | the same |
| a unit, `http://outdoors-orin.local:8130` | an hour of its history (`Yard`, `OutdoorsClient`); a live place is followed |
| nothing | the unit at `PDIGGER_OUTDOORS_URL`, else at `http://outdoors-orin.local:8130` |

| Option | What |
|---|---|
| `--place` | the place, by its id or its name; without it, the first place that has something to draw from above |
| `--camera` | the camera shown, by its stream id; without it, the place's first |
| `--at` | the time shown first: `2026-12-03T06:57:00Z`, or the SDK's words for a time, such as `-15m` |
| `--visit` | a visit chosen from the start; without `--at`, the viewer opens at its middle |
| `--focus` | comma-separated visit IDs to highlight in the camera and both spatial views |
| `--area` | left, bottom, right and top in the place’s coordinates |
| `--view` | open the dashboard (default), map or 3-D scene |
| `--preset` | view the scene from a three-quarter angle (default) or straight down with north up |
| `--mode` | advanced mode uses camera frame boxes. Simple mode uses boxes from the place snapshot |
| `--blocks` | the number of source pixels in each privacy mosaic block. A positive value also hides the unit’s address in the window |

From a unit, the viewer holds one hour (`WINDOW_S`): half before and half after `--at` or the visit's middle, else the
last hour. It asks the unit from a thread of its own:

- what was at the place at the time shown, with `at()`;
- the camera’s nearest stored frame in advanced mode, or the snapshot’s own boxes in simple mode;
- the picture of that frame;
- paths sampled from the last 20 seconds of snapshots, and the full path and report of each chosen visit.

When the place is live and neither `--at` nor `--visit` is given, the viewer also reads the place's live messages (`live()`)
and follows them: `now` moves the end on, events join the feed, and a visit that changed is asked for again. The speed button
then says `LIVE`, and play stops and starts following.

From a recording, what was at the place comes from its `now` messages. A recording of live messages has them (as
`OutdoorsClient::record` writes it, or the fixtures). A recording that `Yard::save` wrote has visits and events but no
positions: the viewer then shows the place without its vehicles and people.

### The window

- The top bar has a step back, play or pause, and a step on (a second, `STEP_S`). Then come the speed (0.5x to 16x), `3-D`
  and the camera (a click shows the next one). Then the scrub bar and the time, and on the right the title and the last
  thing that went wrong.
- The dashboard shows the overhead map and an independently navigable 3-D scene together with the camera overlay, selected report and event feed. The header shows the unit’s vehicle and person counts at the displayed time.
- Open **Views** to choose the dashboard, map or 3-D scene, select a camera by name, or reset the perspective. The **Layers** menu switches the grid, zones, gates, camera sight lines, objects, paths and labels in both spatial views.
- Press `1`, `2` or `3` to show the dashboard, map or scene. Press `T` for north-up, `R` for the three-quarter preset and `C` for the next camera. Shift-drag or use the secondary mouse button to pan the 3-D scene.
- Click a vehicle or a person, on the map, on a visible 3-D surface or in the camera picture, to choose its visit. Each visit chosen is
  drawn in its colour: its box is bold, with a label of its facts; its path is drawn; and its report is the card. Up to
  six can be chosen; a seventh lets the first go. Hovering over a visit, on the map, in the picture or in what
  happened, lights it in every view.
- The keys: space plays and pauses, the arrows step a second, `[` and `]` go to the coming or going before and after.
  Hold Q or E to orbit horizontally and W or S to tilt. T selects the north-up 3-D viewpoint and R restores the three-quarter view.
- The map: drag it to move, scroll to zoom, double-click to show the whole place again. The 3-D scene: drag to turn,
  scroll to come nearer, double-click to frame the place again.

![The same moment in 3-D](img/viewer-3d-yard-synthetic.png)

The top preset uses the same 3-D scene with north up. It keeps the selected visit and camera.

![The north-up 3-D preset on the fixture recording](img/viewer-top-yard-synthetic.png)

## In your own program

`ViewerApp` is the viewer as a part of any egui program. Make it with one of these, then call `app.ui(ui)` each frame:

- `ViewerApp::open(&options)` opens what the viewer's arguments name (`ViewerOptions::parse(args)`).
- `ViewerApp::of_replay(name, replay, &options)` takes a `Replay` you have read.
- `ViewerApp::of_unit(unit, &options)` takes a unit's address or `ClientOptions`.

It also does from code what the window does:

- move in time: `seek(time)`, `step(seconds)`, `play_pause()`, `advance(dt)`, `set_speed(speed)`;
- go to the comings and goings: `next_coming()`, `previous_coming()`;
- choose: `choose(visit)`, then `chosen()` and `trails()` give the visits chosen and their paths;
- look: `set_camera(stream)`, `set_three_d(on)`, `set_area(area)`, `set_orbit(orbit)`, `set_layout(layout)`, `set_preset(preset)` and `set_layers(layers)`;
- read: `time()`, `bounds()`, `moment()` (what was at the place, and the camera's boxes and picture), `events()`, `visits()`,
  `report(visit)`, `feed()`, `status()`.

`wait(timeout)` waits until the unit has answered everything asked. The window does not need it, but pictures made
without a window and tests do.

`live(client, query)` and `live_until(client, query, stop)` give a unit's live messages on a channel, read by a future that
you start on your own runtime.

`ViewerApp::of_unit` and `ViewerApp::open` wait for the unit, so call them outside an async runtime. In an `eframe` app:

```rust
struct MyApp {
    viewer: pdigger_outdoors_viz::ViewerApp,
}

impl eframe::App for MyApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.viewer.ui(ui);
    }
}
```

## The views

Each view takes what the SDK gives (a `Place` of `places()`, the `Now` of `now()` or `at()`, the `Frame`s of a stream,
a visit's `Path`, `VisitReport`s, `Event`s) and draws it into an `egui::Ui`. The views add nothing to what the unit said,
except for default vehicle sizes and the display adjustments described below.

### Vehicle footprints and overlaps

The map and the 3-D view draw each vehicle in the unit's own shape, the one the unit checks its answers with
(`footprint`):

- its length and width from `size_m`, along its heading (`heading_deg`, counter-clockwise from x);
- without `size_m`, its type's (`TYPE_SIZES`): a car (or no type, `VEHICLE_SIZE`) 4.5 by 1.8 m, a pickup 5.5 by 1.8, a
  straight truck 9 by 2.5, a semi-trailer 16.5 by 2.5, a UTV 3 by 2.5, a skid steer or a forklift 3.5 by 2.5, a tractor
  5 by 2.5, other machinery 6 by 2.5, a wheel loader 8 by 2.5, a rail wagon or a locomotive (or a type the table does not
  know, `OTHER_SIZE`) 9 by 2.5;
- without a heading, never a rectangle that points nowhere: a regular octagon around where it is, as wide as the
  vehicle (what it covers whichever way it lies); in 3-D, an eight-sided block.

They draw one answer of the unit at a time (the viewer asks for each step of 0.2 s): a vehicle that is not in an answer
is not drawn then, and nothing is drawn between two answers. And before they draw, they check what they would draw
(`placed`), as the unit checks its answers: two vehicles cannot both be where their shapes overlap by more than a
quarter of the smaller one (`OVERLAP`), or where they cross more than 0.75 m deep (`CROSS_M`). How deep two shapes cross
is their separating-axis depth (`cross_depth`): over the normals of the edges of both, the least that their shadows on a
normal overlap. Two semi-trailers that cross in a '+' share only 0.15 of the smaller one, but they cross 2.5 m deep; two
cars in a 'V', and two vehicles end to end, are caught the same way. Of two such, the one not seen at that moment is
left out; of two seen alike, the less sure one (seen by fewer cameras), or, when both are seen, it is moved out of the
other's way by 0.4 m at most (`APART_STEP_M`), until they overlap and cross no more than that, in four rounds; of two
still on one spot after them, the less seen or sure one is left out. A unit that keeps this rule itself has its answers
drawn as they are. The display pass attempts to separate overlaps in earlier recordings as well. `overlap_share`, `cross_depth` and
`kept_apart` are the rule, for views of your own.

A place whose coordinates are not metres (`units` other than `m`) is drawn as the unit tells it: every object a dot (in
3-D, a slim box) where the unit says, and none weighed against another, as at the unit (`placed(now, false)`).

A visit's label says each trailer's load when the unit tells it (`load.per_trailer`): `semi-trailer · 2 trailers · front
50-75 % full, rear not visible`, or `both 75-100 % full` when they are alike (`trailer_facts`).

### `CameraView`: a camera's picture with its boxes

`CameraView::new(&boxes)` draws a box for everything the unit found in a camera's picture:

- every box is thin;
- a visit chosen (`.chosen(&chosen)`) has a bold box in its colour, with a short label of its facts;
- `.highlight(visit)` lights one.

The boxes come from a stream's frame (`CameraBox::of_frame(&frame)`, the frames of `OutdoorsClient`), or from what was at
the place (`CameraBox::of_now(&now, stream)`). Give it the picture (`.picture(texture, size)`) or only the picture's size
(`.size([w, h])`); without a picture, the boxes are drawn on the slate. `show(ui)` gives back the visit under the pointer.

`picture::decode(&picture.jpeg)` makes an egui image of a unit's picture (`Yard::picture`). `picture::blocks(&image, 24)`
turns it into blocks of 24 pixels, so that nobody can read a plate, a name or a face in it: use it for pictures that
others will see.

### `MapView`: the place from above

`MapView::new(&place, Some(&now), &mut area)` draws the place in its own metres, x to the right and y up:

- its zones as polygons with their names, and its gates;
- each camera as a dot, with what it sees in its own colour;
- every vehicle in the unit's own shape: a rectangle of its size, pointing where it heads, or an octagon when its
  heading is unknown, with the display overlap check described above;
- every person as a dot.

`.chosen(&chosen)` draws the visits chosen in their colours, with their labels, and joins each to the cameras that see it.
`.trails(&trails)` draws paths: `Trail::of_path(&path, until)` makes one of a visit's path (`OutdoorsClient::path`).

`MapArea::of_place(&place, Some(&now))` is the part of the place to show. Dragging, scrolling and double-clicking change
it. A vehicle's size is the unit's (`size_m`); if the unit gives none, it is that of its type (`TYPE_SIZES`, else
`OTHER_SIZE`; of no type `VEHICLE_SIZE`).

### `SceneView`: the place in 3-D

![The 3-D scene alone](img/scene-yard-synthetic.png)

`SceneView::new(&place, Some(&now), &mut orbit)` draws the same things in 3-D, through an `Orbit`:

- the ground with a grid, the zones and the gates;
- each camera on a post of its height, with what it sees on the ground;
- vehicles as boxes of their length, width and height (eight-sided blocks when the heading is not known), with the display overlap check described above, and people as slim boxes;
- the paths of the visits chosen.

`Orbit::framing(&place, Some(&now))` frames the place, `Orbit::of_area(&area)` a part of it, and
`Orbit::top(target, distance)` looks straight down. The scene is painted face by face, back to front, by egui's painter:
it needs no GPU.

### `EventFeed` and `VisitCard`

`EventFeed::new(capacity)` keeps the newest lines (`push_event`, `push_message`), newest first, each with a chip of its
kind's colour (or of its visit's, when chosen). Two buttons show or hide the comings and goings and the other events.

`VisitCard::new(&report, color)` shows a visit's report as a card:

- its facts in one line;
- the first line of `describe()`, in strong letters;
- the rest of the report: looks, load, stops, passes, crossings and cameras.

## Pictures without a window

`raster::render(&ctx, size, pixels_per_point, passes, |ui| ...)` runs a UI in an egui context and paints it in software,
to RGBA and PNG (`.to_png()`). Use a new context for each picture: an egui context sends its fonts and textures only once.

The example `screenshots` makes the pictures of this page; `make pictures` runs it. Given a unit or another recording, and
the viewer's options, it draws those instead. A unit's pictures are then drawn in blocks of 24 pixels, unless `--blocks`
says otherwise (`--blocks 0`: as they are):

`cargo run -p pdigger-outdoors-viz --example screenshots -- out http://outdoors-orin.local:8130 --at -15m --size 1600x900`

`--size` sets the size of the pictures. `--area x0,y0,x1,y1` sets the part of the place shown from above and in 3-D,
in metres.
