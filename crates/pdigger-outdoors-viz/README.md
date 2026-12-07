# pdigger-outdoors-viz

See what a yard unit sees: the place from above and in 3-D, a camera's picture with the unit's boxes, what happened, and
the visits. `pdigger-outdoors-viewer` plays a recording or an hour of a unit's history, or follows a live place. The same
egui views can go into your own Rust program.

## Run the viewer

It needs Rust 1.95 or newer. From the repository's folder:

```sh
cargo install --locked --path crates/pdigger-outdoors-viz
pdigger-outdoors-viewer fixtures/recordings/yard-synthetic.ndjson --visit weighbridge-V000027
pdigger-outdoors-viewer http://outdoors-orin.local:8130 --place weighbridge
```

![The viewer on the recording yard-synthetic at 06:57:00](../../docs/img/viewer-yard-synthetic.png)

The dashboard combines a camera overlay, overhead map, interactive 3-D scene, selected visit report and event feed. Click a vehicle or person in any view to select its visit. Drag the scene to orbit, shift-drag to pan and scroll to zoom. **Views** selects cameras, dashboard layouts and top or three-quarter perspectives. **Layers** controls the site geometry, objects, names and trails in both spatial views.

Use `--place`, `--camera`, `--at`, `--visit`, `--focus`, `--area`, `--view`, `--preset`, `--mode` and `--blocks` to configure a saved recording or a unit. Run `pdigger-outdoors-viewer --help` for the accepted values.

## Views

| View | What it draws |
| --- | --- |
| `CameraView` | a camera's picture with a box for everything the unit found: thin for all, bold for chosen visits, with a short label of the visit's facts |
| `MapView` | the place from above: zones as named polygons, each camera as a dot with its view in its own colour, vehicles in the unit's own shapes (rectangles pointing where they head; octagons when the heading is not known), people as dots, paths |
| `SceneView` | the place in 3-D through an `Orbit`: the ground, zones, cameras on their posts, vehicles and people as boxes (eight-sided blocks when the heading is not known), paths |
| `EventFeed` | what happened, newest first |
| `VisitCard` | a visit's report as a card |
| `ViewerApp` | all of them in one window, with play, pause, step and a scrub bar |
| `raster::render` | any of them without a window or a GPU, to PNG |

They draw what the SDK gives: `Yard`, `Replay` and `OutdoorsClient`; `now()` and `at()` with every object's position in
the place’s coordinates, its heading and size; visits and their paths; frames with boxes; pictures; `live()`.

The views use egui 0.37. The Craft look (theme, buttons, panel layout) comes from storytold's TextureCraft and craft-libs,
under MIT or Apache-2.0: [third-party notices](NOTICE).

[Guide to the views and the viewer](../../docs/viz.md) · [SDK](../pdigger-outdoors-sdk) ·
[Apache License 2.0](LICENSE)
