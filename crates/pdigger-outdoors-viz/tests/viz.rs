//! The views and the viewer, headless: egui contexts fed with input events, the shapes they paint and software-rasterised
//! frames, on the fixture recording `yard-synthetic` (a semi-trailer on the scale at 06:57:00, a person walking by) and
//! the API's fixtures; the viewer of a unit against the SDK's fake unit (no network).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use egui::{
    Color32, ColorImage, Key, Modifiers, MouseWheelSource, MouseWheelUnit, PointerButton, Pos2, RawInput, Rect,
    TextureOptions, TouchPhase, Ui, Vec2, pos2, vec2,
};
use pdigger_outdoors_sdk::testing::{FakeUnit, make_event, make_visit, use_fake};
use pdigger_outdoors_sdk::{
    DateTime, Frame, LiveQuery, Message, Names, Now, OutdoorsClient, Path as WayPath, Place, Replay, VisitReport,
    read_recording,
};
use pdigger_outdoors_viz::craft::{Accent, Brightness, theme};
use pdigger_outdoors_viz::look::{DIM, PALETTE, color_of};
use pdigger_outdoors_viz::raster::render;
use pdigger_outdoors_viz::{
    APART_STEP_M, ApartRow, CROSS_M, CameraBox, CameraView, Chosen, EventFeed, FeedLine, MapArea, MapView, Moment,
    OTHER_SIZE, OVERLAP, Orbit, SPEEDS, SceneView, TYPE_SIZES, Trail, VEHICLE_SIZE, ViewerApp, ViewerInput,
    ViewerOptions, VisitCard, cross_depth, footprint, kept_apart, live, live_until, overlap_share, placed, size_of,
};
use serde_json::{Value, json};

type Input = egui::Event;

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

fn recording() -> PathBuf {
    fixtures().join("recordings/yard-synthetic.ndjson")
}

fn api(name: &str) -> Value {
    serde_json::from_str(&std::fs::read_to_string(fixtures().join("api").join(name)).unwrap()).unwrap()
}

fn time(text: &str) -> DateTime {
    DateTime::parse(text).unwrap()
}

/// The recording at 06:57:00, its place and what was there.
fn at_0657() -> (Replay, Place, Now) {
    let replay = Replay::open(recording()).unwrap();
    let place = replay.places().unwrap().into_vec().remove(0);
    let now = replay.at("2026-12-03T06:57:00Z", "weighbridge").unwrap();
    (replay, place, now)
}

/// The messages of recording lines (a header comes first).
fn messages(lines: &[Value]) -> Vec<Message> {
    let header = json!({"schema": "om3-record-1", "places": [], "streams": []});
    let lines = std::iter::once(&header).chain(lines).map(Value::to_string);
    Replay::of_lines(lines).unwrap().messages().to_vec()
}

/// An egui context with the Craft theme and a clock.
struct Harness {
    ctx: egui::Context,
    size: Vec2,
    time: f64,
}

fn press(pos: Pos2, pressed: bool) -> Input {
    Input::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }
}

fn key(key: Key) -> Input {
    Input::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }
}

fn wheel(dy: f32) -> Input {
    Input::MouseWheel {
        unit: MouseWheelUnit::Point,
        delta: vec2(0.0, dy),
        phase: TouchPhase::Move,
        source: MouseWheelSource::Unknown,
        modifiers: Modifiers::NONE,
    }
}

impl Harness {
    fn new(width: f32, height: f32) -> Harness {
        let ctx = egui::Context::default();
        theme::apply(&ctx, Brightness::MediumDark, Accent::Copper);
        Harness { ctx, size: vec2(width, height), time: 0.0 }
    }

    fn rect(&self) -> Rect {
        Rect::from_min_size(Pos2::ZERO, self.size)
    }

    /// One frame with these input events; returns the number of shapes painted.
    fn frame(&mut self, events: Vec<Input>, mut ui: impl FnMut(&mut Ui)) -> usize {
        self.time += 1.0 / 60.0;
        let input = RawInput {
            screen_rect: Some(self.rect()),
            time: Some(self.time),
            predicted_dt: 1.0 / 60.0,
            events,
            ..RawInput::default()
        };
        let mut output = self.ctx.run_ui(input, &mut ui);
        output.textures_delta.clear();
        output.shapes.len()
    }

    /// Find a drawing's text at its actual layout coordinates and click it.
    fn click_label(&mut self, label: &str, app: &mut ViewerApp) {
        self.time += 1.0 / 60.0;
        let input = RawInput { screen_rect: Some(self.rect()), time: Some(self.time), ..RawInput::default() };
        let mut output = self.ctx.run_ui(input, |ui| app.ui(ui));
        output.textures_delta.clear();
        let center = output
            .shapes
            .iter()
            .rev()
            .find_map(|shape| {
                if let egui::Shape::Text(text) = &shape.shape
                    && text.galley.text() == label
                {
                    Some(text.pos + text.galley.rect.center().to_vec2())
                } else {
                    None
                }
            })
            .unwrap_or_else(|| panic!("missing visible control {label}"));
        self.click(center, |ui| app.ui(ui));
    }

    /// A click at `at` (press in one frame, release in the next).
    fn click(&mut self, at: Pos2, mut ui: impl FnMut(&mut Ui)) {
        self.frame(vec![Input::PointerMoved(at)], &mut ui);
        self.frame(vec![press(at, true)], &mut ui);
        self.frame(vec![press(at, false)], &mut ui);
    }

    /// Two clicks at `at`, at once.
    fn double_click(&mut self, at: Pos2, mut ui: impl FnMut(&mut Ui)) {
        self.frame(vec![Input::PointerMoved(at)], &mut ui);
        for _ in 0..2 {
            self.frame(vec![press(at, true)], &mut ui);
            self.frame(vec![press(at, false)], &mut ui);
        }
    }

    /// A drag from `from` to `to`.
    fn drag(&mut self, from: Pos2, to: Pos2, mut ui: impl FnMut(&mut Ui)) {
        self.frame(vec![Input::PointerMoved(from)], &mut ui);
        self.frame(vec![press(from, true)], &mut ui);
        self.frame(vec![Input::PointerMoved(to)], &mut ui);
        self.frame(vec![press(to, false)], &mut ui);
    }

    /// The wheel turned at `at`, for a few frames.
    fn scroll(&mut self, at: Pos2, dy: f32, mut ui: impl FnMut(&mut Ui)) {
        self.frame(vec![Input::PointerMoved(at)], &mut ui);
        for _ in 0..3 {
            self.frame(vec![wheel(dy)], &mut ui);
        }
    }
}

fn context() -> egui::Context {
    let ctx = egui::Context::default();
    theme::apply(&ctx, Brightness::MediumDark, Accent::Copper);
    ctx
}

// ---- the camera's picture -------------------------------------------------------------------------------------------
#[test]
fn the_boxes_of_a_frame_and_of_a_place() {
    let frame = Frame::from_value(&api("frame-latest.json")).unwrap();
    let boxes = CameraBox::of_frame(&frame);
    let named: Vec<(&str, Option<&str>)> = boxes.iter().map(|b| (b.track.as_str(), b.visit.as_deref())).collect();
    assert_eq!(named, [("v12", Some("weighbridge-V000027")), ("p3", None)], "the person belongs to no visit yet");
    assert_eq!(boxes[0].area, [0.34, 0.42, 0.69, 0.71]);
    let now = Now::from_value(&json!({"place": "weighbridge", "objects": [
        {"id": "weighbridge-V000027", "visit": "weighbridge-V000027", "kind": "vehicle", "label": "Semi + trailer(s)",
         "boxes": {"cam-a": [0.3, 0.4, 0.6, 0.7], "cam-b": [0.1, 0.3, 0.5, 0.7]}, "tracks": {"cam-a": "v12"}},
        {"id": "weighbridge-P000005", "kind": "person", "boxes": {"cam-a": [0.7, 0.3, 0.75, 0.5]}},
        {"id": "weighbridge-V000028", "kind": "vehicle"},
    ]}))
    .unwrap();
    let in_a: Vec<(String, Option<String>)> =
        CameraBox::of_now(&now, "cam-a").into_iter().map(|b| (b.track, b.visit)).collect();
    let person = "weighbridge-P000005".to_owned();
    assert_eq!(
        in_a,
        [("v12".to_owned(), Some("weighbridge-V000027".to_owned())), (person.clone(), Some(person))],
        "named by the stream's track, else by the object's id; the object's id stands for its visit"
    );
    assert_eq!(CameraBox::of_now(&now, "cam-b")[0].track, "weighbridge-V000027");
    assert!(CameraBox::of_now(&now, "cam-c").is_empty());
}

#[test]
fn the_camera_picture_with_its_boxes() {
    let b = |track: &str, visit: Option<&str>, label: Option<&str>, area: [f64; 4]| CameraBox {
        track: track.into(),
        visit: visit.map(str::to_owned),
        kind: None,
        label: label.map(str::to_owned),
        area,
    };
    let boxes = [
        b("v12", Some("weighbridge-V000027"), Some("Semi + trailer(s)"), [0.34, 0.42, 0.69, 0.71]),
        // a person inside a larger box: the pointer picks the smaller
        b("p3", None, Some("Person"), [0.71, 0.39, 0.73, 0.47]),
        b("v20", Some("weighbridge-V000044"), None, [0.65, 0.3, 0.9, 0.6]),
        // chosen, at the top: the label goes under it
        b("v14", Some("weighbridge-V000040"), None, [0.05, 0.0, 0.25, 0.3]),
        // chosen, as tall as the picture: the label goes inside it
        b("v15", Some("weighbridge-V000041"), None, [0.92, 0.0, 0.99, 1.0]),
        // lit from elsewhere (the map, the feed)
        b("v16", Some("weighbridge-V000042"), None, [0.5, 0.75, 0.6, 0.95]),
        b("v17", Some("weighbridge-V000043"), None, [0.1, 0.5, 0.2, 0.6]),
    ];
    let chosen =
        |visit: &str, n: usize| Chosen { visit: visit.into(), color: color_of(n), label: format!("label {n}") };
    let chosen = [chosen("weighbridge-V000027", 0), chosen("weighbridge-V000040", 1), chosen("weighbridge-V000041", 2)];
    let mut h = Harness::new(960.0, 540.0);
    let view = CameraView::new(&boxes).chosen(&chosen).highlight(Some("weighbridge-V000042")).title("Gatehouse");
    let frame = view.fit(h.rect());
    assert_eq!(frame, h.rect(), "1280 x 720 fills 960 x 540");
    let inside_p3 = frame.lerp_inside(vec2(0.72, 0.43));
    let mut hovered = None;
    h.frame(vec![Input::PointerMoved(inside_p3)], |ui| hovered = view.show(ui).hovered);
    h.frame(vec![], |ui| hovered = view.show(ui).hovered);
    assert_eq!(hovered.as_deref(), Some("p3"), "the smallest box under the pointer: by its track without a visit");
    let away = pos2(5.0, 535.0);
    h.frame(vec![Input::PointerMoved(away)], |ui| hovered = view.show(ui).hovered);
    assert!(hovered.is_none());
    // the boxes, bold in their colours, and the labels: above, under and inside
    let shot = render(&context(), vec2(960.0, 540.0), 1.0, 2, |ui| {
        view.show(ui);
    });
    let at = |x: f32, y: f32| shot.pixel(x as usize, y as usize);
    let blue = PALETTE[0].to_array();
    let edge = frame.lerp_inside(vec2(0.34, 0.6));
    assert!((-3..=3).any(|dx| at(edge.x + dx as f32, edge.y) == blue), "the chosen box is drawn in its colour");
    // with a picture under the boxes
    let ctx = context();
    let orange = Color32::from_rgb(200, 100, 50);
    let texture = ctx.load_texture("picture", ColorImage::new([16, 9], vec![orange; 144]), TextureOptions::NEAREST);
    let pictured = CameraView::new(&[]).picture(texture.id(), [16, 9]);
    assert_eq!(pictured.fit(Rect::from_min_size(Pos2::ZERO, vec2(320.0, 320.0))).height(), 180.0);
    let shot = render(&ctx, vec2(320.0, 180.0), 1.0, 2, |ui| {
        pictured.show(ui);
    });
    assert_eq!(shot.pixel(160, 90), orange.to_array(), "the picture fills the view");
    // without a picture, of a camera of another size
    let bare = CameraView::new(&boxes[..1]).size([640, 640]);
    assert_eq!(bare.fit(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 200.0))).width(), 200.0);
    h.frame(vec![], |ui| {
        bare.show(ui);
    });
}

// ---- the place from above -------------------------------------------------------------------------------------------
#[test]
fn the_place_from_above() {
    let (replay, place, now) = at_0657();
    let streams = replay.streams().unwrap().into_vec();
    let truck = replay.visit("weighbridge-V000027").unwrap();
    let chosen = [Chosen::new(&truck.visit, 0)];
    let trails = [
        Trail { visit: "weighbridge-V000027".into(), points: vec![[-6.0, 0.4], [11.82, 0.14]] },
        Trail { visit: "weighbridge-V000017".into(), points: vec![[-6.0, 0.4], [1.8, 0.4]] },
        Trail { visit: "weighbridge-V000019".into(), points: vec![[1.0, 1.0]] },
    ];
    let mut area = MapArea::of_place(&place, Some(&now));
    let start = area;
    assert!(area.min[0] < -20.0 && area.max[0] > 21.0, "the queue and the cameras are in it: {area:?}");
    let mut h = Harness::new(800.0, 600.0);
    let rect = h.rect();
    let tf = area.fit(rect);
    let person = tf.to_screen([11.82, 0.14]);
    let front = tf.to_screen([18.0, 0.4]);
    // the truck is chosen: drawn last, it is what the pointer finds
    let show = |ui: &mut Ui, area: &mut MapArea, chosen: &[Chosen]| {
        let view = MapView::new(&place, Some(&now), area).streams(&streams).chosen(chosen);
        view.highlight(Some("weighbridge-P000005")).trails(&trails).show(ui).hovered
    };
    let mut hovered = None;
    h.frame(vec![Input::PointerMoved(front)], |ui| hovered = show(ui, &mut area, &chosen));
    h.frame(vec![], |ui| hovered = show(ui, &mut area, &chosen));
    assert_eq!(hovered.as_deref(), Some("weighbridge-V000027"));
    // not chosen: the person on top of it is found by its id
    h.frame(vec![Input::PointerMoved(person)], |ui| hovered = show(ui, &mut area, &[]));
    h.frame(vec![], |ui| hovered = show(ui, &mut area, &[]));
    assert_eq!(hovered.as_deref(), Some("weighbridge-P000005"));
    h.frame(vec![], |ui| {
        let map = MapView::new(&place, Some(&now), &mut area);
        hovered = map.paint(&ui.painter_at(rect), Rect::NOTHING, Some(person));
    });
    assert!(hovered.is_none(), "a collapsed map cannot pick the object under the pointer");
    h.frame(vec![Input::PointerMoved(pos2(5.0, 5.0))], |ui| hovered = show(ui, &mut area, &[]));
    assert!(hovered.is_none());
    // drag, scroll, double click
    h.drag(pos2(400.0, 300.0), pos2(450.0, 320.0), |ui| drop(show(ui, &mut area, &chosen)));
    assert!(area.min[0] < start.min[0], "dragged to the right: the map shows more to the left");
    let wide = area.max[0] - area.min[0];
    h.scroll(pos2(400.0, 300.0), 120.0, |ui| drop(show(ui, &mut area, &chosen)));
    assert!(area.max[0] - area.min[0] < wide, "scrolling up comes nearer");
    h.double_click(pos2(400.0, 300.0), |ui| drop(show(ui, &mut area, &chosen)));
    assert_eq!(area, MapArea::of_place(&place, Some(&now)), "a double click shows the whole place again");
    // the truck in its colour, the zones, the scale bar
    let shot = render(&context(), vec2(800.0, 600.0), 1.0, 2, |ui| drop(show(ui, &mut area, &chosen)));
    let middle = tf.to_screen([8.0, 0.14]);
    let [r, _, b, _] = shot.pixel(middle.x as usize, middle.y as usize).map(u16::from);
    assert!(b > r + 60, "the truck in its blue: {:?}", shot.pixel(middle.x as usize, middle.y as usize));
    // a place drawn with odd parts: a camera that stands nowhere, a zone of two corners, a gate of one end, a camera of
    // no stream that is known
    let odd = Place::from_value(&json!({
        "id": "odd", "units": "relative", "streams": ["cam-y", "cam-z"],
        "zones": [{"id": "flat", "polygon": [[0, 0], [1, 1]]}, {"id": "pad", "name": null, "polygon": [[0, 0], [4, 0], [4, 4]]}],
        "gates": [{"id": "end", "line": [[0, 0]]}, {"id": "bar", "line": [[0, 5], [4, 5]]}],
        "cameras": [{"stream": "cam-z"}, {"stream": "cam-y", "x": 2.0, "y": -2.0}],
    }))
    .unwrap();
    let mut odd_area = MapArea::of_place(&odd, None);
    h.frame(vec![], |ui| {
        MapView::new(&odd, None, &mut odd_area).show(ui);
    });
    // a place with nothing drawn: what is there, or 40 by 40 around its origin
    let bare = Place::from_value(&json!({"id": "bare"})).unwrap();
    assert_eq!(MapArea::of_place(&bare, None), MapArea::new([-23.2, -23.2], [23.2, 23.2]));
    let lone = MapArea::of_place(&bare, Some(&now));
    assert!(lone.min[0] < 11.82 && lone.max[0] > 11.82);
    // ways
    let path = WayPath::from_value(&api("visit-path.json")).unwrap();
    assert_eq!(
        Trail::of_path(&path, None).points,
        [[-6.2, 0.4], [-2.2, 0.4], [1.8, 0.4], [3.8, 0.4]],
        "the last point of the thinned path stays in its trail"
    );
    let until = Trail::of_path(&path, Some(time("2026-12-03T05:31:22.250Z")));
    assert_eq!(until, Trail { visit: "weighbridge-V000017".into(), points: vec![[-6.2, 0.4], [-2.2, 0.4]] });
}

#[test]
fn vehicles_have_the_size_of_their_type() {
    let object = |extra: Value| {
        let mut o = json!({"id": "o", "kind": "vehicle", "position": {"x": 0.0, "y": 0.0}, "heading_deg": 90.0});
        o.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        pdigger_outdoors_sdk::YardObject::from_value(&o).unwrap()
    };
    assert_eq!(size_of(&object(json!({"size_m": [10.0, 2.0, 3.0]}))), [10.0, 2.0, 3.0], "the unit's size first");
    // the unit's lengths and widths of the types, and 9 by 2.5 m of a type the table does not know
    assert_eq!(size_of(&object(json!({"type": "semi_trailer"}))), [16.5, 2.5, 4.0]);
    assert_eq!(size_of(&object(json!({"type": "pickup"}))), [5.5, 1.8, 1.9]);
    assert_eq!(size_of(&object(json!({"type": "boat"}))), OTHER_SIZE);
    assert_eq!(size_of(&object(json!({"type": ""}))), VEHICLE_SIZE);
    assert_eq!(size_of(&object(json!({}))), VEHICLE_SIZE);
    assert_eq!(size_of(&object(json!({"type": "straight_truck", "size_m": [0.0, 2.4, 3.0]}))), [9.0, 2.5, 3.5]);
    assert_eq!(TYPE_SIZES.len(), 12);
    // heading north (90°): front left, front right, back right, back left
    let corners = footprint(&object(json!({"type": "car"}))).unwrap();
    let rounded: Vec<[f64; 2]> =
        corners.iter().map(|[x, y]| [(x * 100.0).round() / 100.0, (y * 100.0).round() / 100.0]).collect();
    assert_eq!(rounded, [[-0.9, 2.25], [0.9, 2.25], [0.9, -2.25], [-0.9, -2.25]]);
    assert!(footprint(&pdigger_outdoors_sdk::YardObject::from_value(&json!({"id": "x"})).unwrap()).is_none());
    // no heading: a regular octagon as wide as the car, its corners at 22.5° - k · 45° (clockwise), never a rectangle at 0°
    let round = footprint(&object(json!({"type": "car", "heading_deg": null}))).unwrap();
    assert_eq!(round.len(), 8);
    let r = 0.9 / std::f64::consts::FRAC_PI_8.cos();
    for (k, [x, y]) in round.iter().enumerate() {
        let a = std::f64::consts::FRAC_PI_8 * (1.0 - 2.0 * k as f64);
        assert!((x - r * a.cos()).abs() < 1e-12 && (y - r * a.sin()).abs() < 1e-12, "corner {k}: {x} {y}");
    }
    let area = pdigger_outdoors_viz::apart::polygon_area(&round);
    assert!((area - 8.0 * 0.81 * std::f64::consts::FRAC_PI_8.tan()).abs() < 1e-9, "{area}");
}

#[test]
fn no_two_vehicles_on_one_spot() {
    assert_eq!((OVERLAP, CROSS_M, APART_STEP_M), (0.25, 0.75, 0.4));
    let t = "2026-12-03T06:57:00Z";
    let vehicle = |id: &str, x: f64, y: f64, extra: Value| {
        let mut o = json!({
            "id": id, "visit": id, "kind": "vehicle", "type": "car", "position": {"x": x, "y": y}, "heading_deg": 0.0,
            "size_m": [4.0, 2.0, 1.5], "seen": t, "cameras": ["cam-1"],
        });
        o.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        o
    };
    let now =
        |objects: Vec<Value>| Now::from_value(&json!({"place": "weighbridge", "time": t, "objects": objects})).unwrap();
    let answer = now(vec![
        vehicle("A", 0.0, 0.0, json!({})),
        vehicle("B", 2.9, 0.0, json!({})), // seen, 1.1 m deep: moved 0.365 m out of A's way
        vehicle("C", 20.0, 0.0, json!({})),
        vehicle("D", 20.5, 0.0, json!({"seen": "2026-12-03T06:56:58Z"})), // held over C: left out
        vehicle("E", 40.0, 0.0, json!({"heading_deg": null})),
        vehicle("F", 40.0, 1.2, json!({"heading_deg": null})), // round, seen: moved up
        vehicle("G", 60.0, 0.0, json!({"seen": null, "cameras": []})), // told, never seen
        vehicle("H", 60.0, 0.5, json!({"seen": null})),        // told, not seen now: G goes
        json!({"id": "P", "kind": "person", "position": {"x": 0.0, "y": 0.0}}), // people are not weighed
        json!({"id": "N", "kind": "vehicle"}),
    ]);
    let drawn = placed(Some(&answer), true);
    let ids: Vec<&str> = drawn.iter().map(|p| p.object.id.as_str()).collect();
    assert_eq!(ids, ["A", "B", "C", "E", "F", "H", "P"]);
    assert!((drawn[1].at[0] - 3.265).abs() < 1e-3, "{:?}", drawn[1].at);
    let b = drawn[1].outline.as_ref().unwrap();
    assert!((b[0][0] - 5.265).abs() < 1e-3);
    assert!(drawn[4].at[1] > 1.2 && drawn[4].outline.as_ref().unwrap().len() == 8);
    assert!(drawn[6].outline.is_none());
    // what is drawn never overlaps by more than a quarter, nor crosses deeper than 0.75 m
    let shapes: Vec<&Vec<[f64; 2]>> = drawn.iter().filter_map(|p| p.outline.as_ref()).collect();
    for (i, p) in shapes.iter().enumerate() {
        for q in &shapes[i + 1..] {
            assert!(overlap_share(p, q) <= OVERLAP, "{}", overlap_share(p, q));
            assert!(cross_depth(p, q) <= CROSS_M, "{}", cross_depth(p, q));
        }
    }
    assert!(placed(None, true).is_empty());
    // two semi-trailers told in a '+', only 0.15 of the smaller one: the one not seen then is left out
    let cross = now(vec![
        vehicle("S1", 0.0, 0.0, json!({"type": "semi_trailer", "size_m": null})),
        vehicle("S2", 0.0, 0.0, json!({"type": "semi_trailer", "size_m": null, "heading_deg": 90.0, "seen": null})),
    ]);
    assert_eq!(placed(Some(&cross), true).iter().map(|p| p.object.id.as_str()).collect::<Vec<_>>(), ["S1"]);
    // a place whose coordinates are not metres: every object a dot where the unit says, none weighed (as at the unit)
    let dots = placed(Some(&answer), false);
    let ids: Vec<&str> = dots.iter().map(|p| p.object.id.as_str()).collect();
    assert_eq!(ids, ["A", "B", "C", "D", "E", "F", "G", "H", "P"]);
    assert!(dots.iter().all(|p| p.outline.is_none() && Some((p.at[0], p.at[1])) == p.object.position()));
    // the map and the scene draw it so: D is not drawn, nor found under the pointer
    let place = Place::from_value(&json!({"id": "weighbridge", "units": "m"})).unwrap();
    let mut area = MapArea::new([-5.0, -10.0], [65.0, 10.0]);
    let mut h = Harness::new(800.0, 300.0);
    let tf = area.fit(h.rect());
    let mut hovered = None;
    // where C and D would both be, the one on top is C; where only D would be, there is nothing
    for (at, found) in [([20.2, 0.0], Some("C")), ([22.4, 0.0], None)] {
        for _ in 0..2 {
            h.frame(vec![Input::PointerMoved(tf.to_screen(at))], |ui| {
                hovered = MapView::new(&place, Some(&answer), &mut area).show(ui).hovered
            });
        }
        assert_eq!(hovered.as_deref(), found, "D is left out");
    }
    // an answer without C: C is not drawn then
    let next = now(vec![vehicle("A", 0.0, 0.0, json!({}))]);
    let c = tf.to_screen([20.0, 0.0]);
    for _ in 0..2 {
        h.frame(vec![Input::PointerMoved(c)], |ui| {
            hovered = MapView::new(&place, Some(&next), &mut area).show(ui).hovered
        });
    }
    assert!(hovered.is_none());
    // in a place whose coordinates are not metres D is drawn too, a dot where the unit says
    let relative = Place::from_value(&json!({"id": "weighbridge", "units": "relative"})).unwrap();
    for _ in 0..2 {
        h.frame(vec![Input::PointerMoved(tf.to_screen([20.5, 0.0]))], |ui| {
            hovered = MapView::new(&relative, Some(&answer), &mut area).show(ui).hovered
        });
    }
    assert_eq!(hovered.as_deref(), Some("D"));
    let chosen = [Chosen { visit: "F".into(), color: PALETTE[0], label: "car".into() }];
    let mut orbit = Orbit::of_area(&area);
    let shot = render(&context(), vec2(800.0, 300.0), 1.0, 2, |ui| {
        SceneView::new(&place, Some(&answer), &mut orbit).chosen(&chosen).show(ui);
    });
    let blue = shot.rgba.chunks(4).filter(|p| u16::from(p[2]) > u16::from(p[0]) + 60 && p[2] > 120).count();
    assert!(blue > 20, "{blue} pixels of the chosen octagon");
}

/// Numbers that look random, the same every time (xorshift).
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn uniform(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * (self.next() >> 11) as f64 / (1_u64 << 53) as f64
    }

    fn pick<T: Copy>(&mut self, items: &[T]) -> T {
        items[(self.next() % items.len() as u64) as usize]
    }
}

/// Whether no two of what `kept_apart` leaves drawn (moved, without those left out) are on one spot.
fn all_apart(rows: &[ApartRow], out: &BTreeMap<String, Option<[f64; 2]>>) -> bool {
    let drawn: Vec<Vec<[f64; 2]>> = rows
        .iter()
        .filter_map(|r| {
            let [dx, dy] = out.get(&r.key).copied().unwrap_or(Some([0.0, 0.0]))?;
            Some(r.shape.iter().map(|c| [c[0] + dx, c[1] + dy]).collect())
        })
        .collect();
    let apart = |p: &[[f64; 2]], q: &[[f64; 2]]| overlap_share(p, q) <= OVERLAP && cross_depth(p, q) <= CROSS_M;
    drawn.iter().enumerate().all(|(i, p)| drawn[i + 1..].iter().all(|q| apart(p, q)))
}

#[test]
fn kept_apart_leaves_no_two_on_one_spot() {
    // 4 m by 2 m along x, at (x, 0); what kept_apart gives, moves to 0.001 m
    let rect = |x: f64| vec![[x - 2.0, -1.0], [x + 2.0, -1.0], [x + 2.0, 1.0], [x - 2.0, 1.0]];
    let row = |key: &str, x: f64, seen: u8, rank: &[f64]| ApartRow {
        key: key.into(),
        shape: rect(x),
        seen,
        rank: rank.to_vec(),
    };
    let cases = [
        (
            "sandwich",
            vec![row("a", 0.0, 2, &[3.0]), row("b", 3.0, 2, &[1.0]), row("d", 6.2, 2, &[2.0])],
            vec![("b", None)],
        ),
        (
            "sandwich, middle surest",
            vec![row("a", 0.0, 2, &[1.0]), row("b", 3.0, 2, &[3.0]), row("d", 6.2, 2, &[2.0])],
            vec![("a", Some([-0.265, 0.0])), ("d", Some([0.065, 0.0]))],
        ),
        ("two cars", vec![row("a", 0.0, 2, &[]), row("b", 2.9, 2, &[])], vec![("b", Some([0.365, 0.0]))]),
        ("held one on a seen one", vec![row("a", 0.0, 1, &[]), row("b", 0.5, 2, &[])], vec![("a", None)]),
        (
            "sandwich, middle held",
            vec![row("a", 0.0, 2, &[3.0]), row("b", 3.0, 1, &[1.0]), row("d", 6.2, 2, &[2.0])],
            vec![("b", None)],
        ),
        (
            "chain, 0.4 m overlaps",
            vec![row("a", 0.0, 2, &[3.0]), row("b", 3.6, 2, &[2.0]), row("c", 7.2, 2, &[1.0])],
            vec![],
        ),
    ];
    for (name, rows, expected) in &cases {
        let out = kept_apart(rows, OVERLAP, APART_STEP_M, CROSS_M);
        let near = |a: [f64; 2], b: [f64; 2]| (a[0] - b[0]).abs() < 1e-3 && (a[1] - b[1]).abs() < 1e-3;
        let same = out.len() == expected.len()
            && expected.iter().all(|(key, want)| match (out.get(*key), want) {
                (Some(Some(got)), Some(want)) => near(*got, *want),
                (Some(got), want) => got.is_none() && want.is_none(),
                (None, _) => false,
            });
        assert!(same, "{name}: {out:?}");
        assert!(all_apart(rows, &out), "{name}");
    }
    // random scenes of 2 to 6 vehicles: cars, pickups and long ones, some turned
    let mut rng = Rng(7);
    for scene in 0..2000 {
        let rows: Vec<ApartRow> = (0..2 + rng.next() % 5)
            .map(|i| {
                let (x, y) = (rng.uniform(0.0, 14.0), rng.uniform(-1.5, 1.5));
                let (l, w) = rng.pick(&[(4.0, 2.0), (4.5, 1.8), (9.0, 2.5)]);
                let (s, c) = rng.pick(&[0.0_f64, 0.0, 0.0, 15.0, 90.0]).to_radians().sin_cos();
                let corners = [(l, -w), (l, w), (-l, w), (-l, -w)].map(|(u, v)| (u / 2.0, v / 2.0));
                let shape = corners.iter().map(|(u, v)| [x + u * c - v * s, y + u * s + v * c]).collect();
                let (seen, rank) = (rng.pick(&[2, 2, 2, 1, 0]), vec![(rng.next() % 4) as f64]);
                ApartRow { key: format!("k{i}"), shape, seen, rank }
            })
            .collect();
        let out = kept_apart(&rows, OVERLAP, APART_STEP_M, CROSS_M);
        assert!(all_apart(&rows, &out), "scene {scene}: {out:?}");
    }
}

// ---- the place in 3-D -----------------------------------------------------------------------------------------------
#[test]
fn the_place_in_3d() {
    let (replay, place, now) = at_0657();
    let truck = replay.visit("weighbridge-V000027").unwrap();
    let chosen = [Chosen::new(&truck.visit, 0)];
    let trails = [
        Trail { visit: "weighbridge-V000027".into(), points: vec![[-6.0, 0.4], [11.82, 0.14]] },
        Trail { visit: "weighbridge-V000017".into(), points: vec![[-6.0, 0.4], [1.8, 0.4]] },
    ];
    let mut orbit = Orbit::framing(&place, Some(&now));
    let start = orbit;
    let mut h = Harness::new(600.0, 400.0);
    let show = |ui: &mut Ui, orbit: &mut Orbit| {
        let view = SceneView::new(&place, Some(&now), orbit).chosen(&chosen).trails(&trails);
        view.highlight(Some("weighbridge-P000005")).show(ui);
    };
    h.drag(pos2(300.0, 200.0), pos2(360.0, 230.0), |ui| show(ui, &mut orbit));
    assert_ne!(orbit.yaw, start.yaw, "a drag orbits");
    h.scroll(pos2(300.0, 200.0), 120.0, |ui| show(ui, &mut orbit));
    assert!(orbit.distance < start.distance, "scrolling comes nearer");
    h.double_click(pos2(300.0, 200.0), |ui| show(ui, &mut orbit));
    assert_eq!(orbit, Orbit::framing(&place, Some(&now)), "a double click frames the place again");
    // the truck's box in its colour
    let shot = render(&context(), vec2(600.0, 400.0), 1.0, 2, |ui| show(ui, &mut orbit));
    let blue = PALETTE[0].to_array();
    let lit = shot.rgba.chunks(4).filter(|p| u16::from(p[2]) > u16::from(p[0]) + 60 && p[2] > 120).count();
    assert!(lit > 200, "{lit} pixels of the chosen truck (blue: {blue:?})");
    // from inside the queue, looking away: what is behind the eye is not drawn
    let mut away = Orbit { target: [-10.0, 0.0, 1.0], yaw: 0.0, pitch: 0.2, distance: 1.0, fov_y: 0.8 };
    h.frame(vec![], |ui| show(ui, &mut away));
    // from far away along the ground: the zones are slivers
    let mut low = Orbit { pitch: 0.0, distance: 1500.0, ..Orbit::framing(&place, Some(&now)) };
    h.frame(vec![], |ui| show(ui, &mut low));
    // a camera that stands nowhere, a person without a place
    let odd = Place::from_value(&json!({"id": "odd", "cameras": [{"stream": "cam-z"}]})).unwrap();
    let nobody = Now::from_value(&json!({"place": "odd", "objects": [{"id": "p", "kind": "person"}]})).unwrap();
    let mut framing = Orbit::framing(&odd, Some(&nobody));
    h.frame(vec![], |ui| {
        SceneView::new(&odd, Some(&nobody), &mut framing).show(ui);
    });
}

// ---- what happened, and the cards -----------------------------------------------------------------------------------
#[test]
fn the_feed_of_what_happened() {
    let (replay, _, _) = at_0657();
    let events = replay.events("weighbridge").unwrap().into_vec();
    let arrived = events.iter().find(|e| e.kind == "arrived").unwrap();
    let line = FeedLine::event(arrived);
    assert_eq!(line.text, "05:31:20Z weighbridge-V000017 arrived");
    assert!(line.is_coming_or_going());
    let mut feed = EventFeed::new(5);
    let mut h = Harness::new(420.0, 300.0);
    h.frame(vec![], |ui| assert!(feed.show(ui, &[]).is_none()));
    events.iter().for_each(|e| feed.push_event(e));
    assert_eq!(feed.len(), 5, "the newest five lines");
    assert_eq!(feed.lines().next().unwrap().text, "06:28:00Z weighbridge: cameras only roughly aligned");
    // live messages: a visit (with its change, or its state without one), an event; the others say nothing
    let visit = |change: Value| {
        let visit = make_visit(json!({"id": "weighbridge-V000030", "start": "2026-12-03T07:00:01Z", "end": null}));
        json!({"id": 200, "time": "2026-12-03T07:00:02Z", "kind": "visit", "data": {"change": change, "visit": visit}})
    };
    let event = make_event("left", json!({"time": "2026-12-03T07:01:00Z", "visit": "weighbridge-V000030"}));
    let said = messages(&[
        visit(json!("opened")),
        visit(Value::Null),
        json!({"id": 202, "time": "2026-12-03T07:01:00.4Z", "kind": "event", "data": event}),
        json!({"time": "2026-12-03T07:01:01Z", "kind": "now", "data": {"place": "weighbridge", "objects": []}}),
    ]);
    let lines: Vec<Option<FeedLine>> = said.iter().map(FeedLine::message).collect();
    let opened = lines[0].as_ref().unwrap();
    assert_eq!((opened.kind.as_str(), opened.visit.as_deref()), ("opened", Some("weighbridge-V000030")));
    assert!(opened.text.starts_with("07:00:02Z "), "{}", opened.text);
    assert_eq!(lines[1].as_ref().unwrap().kind, "open", "without a change: the visit's state");
    assert_eq!(lines[2].as_ref().unwrap().kind, "left");
    assert!(lines[3].is_none());
    said.iter().for_each(|m| feed.push_message(m));
    assert_eq!(feed.lines().next().unwrap().kind, "left");
    let report = replay.visit("weighbridge-V000017").unwrap();
    let ended = FeedLine::report(&report);
    assert_eq!(
        ended.text,
        "05:34:02Z semi-trailer weighbridge-V000017, 2026-12-03 05:31:20Z to 05:34:02Z (2 min 42 s), complete"
    );
    let open = replay.visit("weighbridge-V000027").unwrap();
    assert_eq!(FeedLine::report(&open).time, open.start(), "an open visit: its start");
    feed.push(ended);
    // the toggles at the right of the header: the other events, then the comings and goings
    let chosen = [Chosen::new(&report.visit, 0), Chosen::new(&open.visit, 1)];
    h.click(pos2(420.0 - 11.0, 11.0), |ui| {
        feed.show(ui, &chosen);
    });
    assert!(!feed.show_others && feed.lines().all(FeedLine::is_coming_or_going));
    h.click(pos2(420.0 - 39.0, 11.0), |ui| {
        feed.show(ui, &chosen);
    });
    assert!(!feed.show_comings && feed.lines().next().is_none());
    (feed.show_comings, feed.show_others) = (true, true);
    let mut hovered = None;
    h.frame(vec![Input::PointerMoved(pos2(60.0, 45.0))], |ui| hovered = feed.show(ui, &chosen));
    h.frame(vec![], |ui| hovered = feed.show(ui, &chosen));
    assert_eq!(hovered.as_deref(), Some("weighbridge-V000017"), "the newest line, of the visit that ended");
    feed.clear();
    assert!(feed.is_empty() && EventFeed::default().is_empty());
}

#[test]
fn a_visit_as_a_card() {
    let (replay, _, _) = at_0657();
    let report = replay.visit("weighbridge-V000017").unwrap();
    let card = VisitCard::new(&report, PALETTE[1]);
    let lines = card.lines();
    assert_eq!(lines[0], "semi-trailer weighbridge-V000017, 2026-12-03 05:31:20Z to 05:34:02Z (2 min 42 s), complete");
    assert_eq!(lines[1], "looks: white cab, silver body, 2 trailers");
    let mut h = Harness::new(400.0, 300.0);
    assert!(h.frame(vec![], |ui| card.show(ui)) > 0);
    let bare = VisitReport::new(
        pdigger_outdoors_sdk::Visit::from_value(&json!({"id": "x", "state": "open", "start": "2026-12-03T05:00:00Z"}))
            .unwrap(),
        Names::default(),
    );
    h.frame(vec![], |ui| VisitCard::new(&bare, DIM).show(ui));
}

// ---- the viewer of a recording --------------------------------------------------------------------------------------
fn options(at: Option<&str>, visit: Option<&str>) -> ViewerOptions {
    ViewerOptions {
        input: Some(ViewerInput::File(recording())),
        at: at.map(str::to_owned),
        visit: visit.map(str::to_owned),
        ..ViewerOptions::default()
    }
}

#[test]
fn the_viewer_steps_and_plays_a_recording() {
    let mut app = ViewerApp::open(&options(Some("2026-12-03T06:57:00Z"), None)).unwrap();
    assert_eq!(app.title(), "Weighbridge · yard-synthetic.ndjson");
    assert_eq!((app.place().id.as_str(), app.camera(), app.camera_name()), ("weighbridge", Some("cam-a"), "Gatehouse"));
    let (start, end) = app.bounds();
    assert_eq!(
        (start, end),
        (time("2026-12-03T05:00:09Z"), time("2026-12-03T07:00:00Z")),
        "the place's first and last data"
    );
    assert_eq!(app.time(), time("2026-12-03T06:57:00Z"));
    assert!(app.wait(Duration::ZERO), "a recording answers at once");
    let moment = app.moment().unwrap();
    assert_eq!((moment.time, moment.camera.as_deref()), (time("2026-12-03T06:57:00Z"), Some("cam-a")));
    assert_eq!(moment.now.as_ref().unwrap().objects.len(), 3);
    assert_eq!(moment.boxes.len(), 1, "the truck in the picture of cam-a");
    assert!(moment.picture.is_none() && moment.picture_time.is_none(), "a recording has no pictures");
    assert_eq!(app.feed().lines().next().unwrap().text, "06:28:00Z weighbridge: cameras only roughly aligned");
    assert_eq!(app.events().len(), 20);
    assert!(app.visits().iter().any(|v| v.id() == "weighbridge-V000027"));
    // steps, seeking back (the feed is read again), comings and goings
    app.step(-1.0);
    assert_eq!(app.time(), time("2026-12-03T06:56:59Z"));
    app.seek(time("2026-12-03T05:31:21Z"));
    assert_eq!(app.feed().len(), 3, "stream up, aligned, and the truck's arrival");
    let next = app.next_coming().unwrap();
    assert_eq!((next.kind.as_str(), app.time()), ("left", time("2026-12-03T05:34:02.050Z")));
    let back = app.previous_coming().unwrap();
    assert_eq!((back.kind.as_str(), app.time()), ("arrived", time("2026-12-03T05:31:20.250Z")));
    app.seek(start);
    assert!(app.previous_coming().is_none());
    app.seek(end);
    assert!(app.next_coming().is_none());
    // playing: from the start when at the end, then on at the speed, to the end
    app.play_pause();
    assert!(app.is_playing() && app.time() == start);
    app.cycle_speed();
    assert_eq!(app.speed(), 2.0);
    app.advance(1.5);
    assert_eq!(app.time(), DateTime::from_ms(start.ms() + 3000));
    app.set_speed(1000.0);
    assert_eq!(app.speed(), 64.0);
    app.cycle_speed();
    assert_eq!(app.speed(), SPEEDS[1], "a speed that is not offered: the usual one next");
    app.seek(time("2026-12-03T06:59:59Z"));
    app.advance(5.0);
    assert!(!app.is_playing() && app.time() == end, "it stops at the end");
    app.play_pause();
    app.play_pause();
    assert!(!app.is_playing());
    assert!(!app.is_live() && app.status().is_none());
    // the cameras
    app.next_camera();
    assert_eq!(app.camera_name(), "Scale house");
    app.set_camera(None);
    assert_eq!(app.camera_name(), "no camera");
    assert!(app.moment().unwrap().boxes.is_empty());
    app.next_camera();
    assert_eq!(app.camera(), Some("cam-a"));
    app.set_camera(Some("cam-q"));
    assert_eq!(app.camera_name(), "cam-q", "a stream it does not know by its id");
    app.seek(time("2026-12-03T05:10:00Z"));
    assert!(app.moment().unwrap().now.as_ref().unwrap().objects.is_empty(), "nothing there");
}

#[test]
fn the_viewer_takes_no_harm_from_odd_numbers() {
    let mut app = ViewerApp::open(&options(Some("2026-12-03T06:57:00Z"), None)).unwrap();
    let (start, end) = app.bounds();
    app.step(f64::INFINITY);
    assert_eq!(app.time(), end);
    app.step(f64::NEG_INFINITY);
    app.step(f64::NAN);
    assert_eq!(app.time(), start, "NaN does not move");
    app.set_speed(f32::NAN);
    assert_eq!(app.speed(), 1.0, "nor does it change the speed");
    app.play_pause();
    app.advance(f64::NAN);
    app.advance(-5.0);
    assert!(app.is_playing() && app.time() == start, "nor does a time that goes back");
    app.advance(1.0);
    assert_eq!(app.time(), DateTime::from_ms(start.ms() + 1000));
}

#[test]
fn the_viewer_chooses_visits() {
    let mut app = ViewerApp::open(&options(None, Some("weighbridge-V000027"))).unwrap();
    // the middle of the visit, which is still open: its start
    assert_eq!(app.time(), time("2026-12-03T06:52:00Z"));
    let chosen = app.chosen();
    assert_eq!(chosen.len(), 1);
    assert_eq!(chosen[0].label, "semi-trailer · 1 trailer · 25-50 % full · about 12 block trays");
    app.seek(time("2026-12-03T06:59:00Z"));
    let trails = app.trails();
    assert_eq!(trails.len(), 1);
    assert_eq!(trails[0].points, [[11.82, 0.14], [11.82, 0.14], [11.82, 0.14]], "its places in the recorded `now`s");
    app.choose("weighbridge-V999999");
    assert_eq!(app.chosen()[1].label, "weighbridge-V999999", "a visit it does not hold: its id");
    assert_eq!(app.trails().len(), 1);
    app.choose("weighbridge-V000027");
    assert_eq!(app.chosen().iter().map(|c| c.color).collect::<Vec<_>>(), [color_of(1)], "the colours stay");
    app.choose("weighbridge-V000027");
    assert_eq!(app.chosen()[1].color, color_of(0), "the free colour");
    for n in 0..6 {
        app.choose(&format!("weighbridge-V00010{n}"));
    }
    let ids: Vec<String> = app.chosen().into_iter().map(|c| c.visit).collect();
    assert_eq!(ids.len(), 6);
    assert!(!ids.contains(&"weighbridge-V999999".to_owned()), "a seventh lets the first go");
    assert!(app.report("weighbridge-V000017").is_some() && app.report("weighbridge-V100000").is_none());
    // a visit at the start, by --visit and --at
    let at = ViewerApp::open(&options(Some("-1h"), Some("weighbridge-V000017"))).unwrap();
    assert_eq!(at.time(), time("2026-12-03T06:00:00Z"), "--at counts from the end of the place's data");
    let camera = ViewerOptions { camera: Some("cam-b".into()), ..options(None, None) };
    assert_eq!(ViewerApp::open(&camera).unwrap().camera(), Some("cam-b"));
}

#[test]
fn the_viewer_draws_and_answers_the_keys_and_the_buttons() {
    let mut app = ViewerApp::open(&options(Some("2026-12-03T06:57:00Z"), None)).unwrap();
    let mut h = Harness::new(1280.0, 720.0);
    let mut ui = |ui: &mut Ui| app.ui(ui);
    h.frame(vec![], &mut ui);
    h.frame(vec![key(Key::ArrowLeft)], &mut ui);
    h.frame(vec![key(Key::ArrowRight), key(Key::OpenBracket)], &mut ui);
    h.frame(vec![key(Key::CloseBracket)], &mut ui);
    h.frame(vec![key(Key::Space)], &mut ui);
    drop(ui);
    assert!(app.is_playing() && app.time() > time("2026-12-03T06:22:00Z"), "the next coming, then play");
    // the top bar: back, play, on, speed, 3-D, the camera, the scrub bar
    let mut ui = |ui: &mut Ui| app.ui(ui);
    h.click(pos2(53.0, 20.0), &mut ui);
    h.click(pos2(21.0, 20.0), &mut ui);
    h.click(pos2(85.0, 20.0), &mut ui);
    h.click(pos2(126.0, 20.0), &mut ui);
    h.click(pos2(176.0, 20.0), &mut ui);
    h.click(pos2(264.0, 20.0), &mut ui);
    drop(ui);
    assert!(!app.is_playing() && app.speed() == 2.0 && app.three_d() && app.camera() == Some("cam-b"));
    let (start, end) = app.bounds();
    let mut ui = |ui: &mut Ui| app.ui(ui);
    h.click(pos2(375.0 + 0.5 * 281.6, 20.0), &mut ui);
    drop(ui);
    let middle = start.ms() + (end.ms() - start.ms()) / 2;
    assert!((app.time().ms() - middle).abs() < 120_000, "the scrub bar's middle: {}", app.time());
    // the map: a click on the truck chooses its visit; its card shows
    app.set_three_d(false);
    app.seek(time("2026-12-03T06:57:00Z"));
    let area = MapArea::new([-25.0, -15.0], [25.0, 15.0]);
    app.set_area(area);
    let mut ui = |ui: &mut Ui| app.ui(ui);
    h.frame(vec![], &mut ui);
    let place = Rect::from_min_max(pos2(8.0, 76.0), pos2(705.0, 712.0));
    let truck = area.fit(place).to_screen([16.0, 0.14]);
    h.click(truck, &mut ui);
    drop(ui);
    let chosen: Vec<String> = app.chosen().into_iter().map(|c| c.visit).collect();
    assert_eq!(chosen, ["weighbridge-V000027"], "a click on the map chooses");
    let shot = render(&context(), vec2(1280.0, 720.0), 1.0, 3, |ui| app.ui(ui));
    assert!(shot.count_not([0, 0, 0, 0], 0) > 0);
    // the camera's picture: a click on the truck's box lets it go again
    app.set_camera(Some("cam-a"));
    let mut ui = |ui: &mut Ui| app.ui(ui);
    let camera = Rect::from_min_max(pos2(727.0, 76.0), pos2(1272.0, 372.0));
    let shown = CameraView::new(&[]).fit(camera);
    h.click(shown.lerp_inside(vec2(0.5, 0.55)), &mut ui);
    // the feed: hovering a line lights its visit
    h.frame(vec![Input::PointerMoved(pos2(900.0, 600.0))], &mut ui);
    h.frame(vec![], &mut ui);
    drop(ui);
    assert!(app.chosen().is_empty(), "a click in the picture chooses, or lets go");
    // in 3-D, and too small for the layout
    app.set_three_d(true);
    app.set_orbit(Orbit::top([0.0, 0.0, 0.0], 80.0));
    let mut ui = |ui: &mut Ui| app.ui(ui);
    h.frame(vec![], &mut ui);
    let mut tiny = Harness::new(120.0, 80.0);
    tiny.frame(vec![], &mut ui);
}

#[test]
fn what_the_viewer_cannot_open() {
    let unknown = ViewerOptions { place: Some("harbour".into()), ..options(None, None) };
    let error = ViewerApp::open(&unknown).err().unwrap();
    assert_eq!(error.to_string(), "not_found: no place harbour: there are weighbridge, loading-yard, north-gate");
    let named = ViewerOptions { place: Some("North gate".into()), ..options(None, None) };
    assert_eq!(ViewerApp::open(&named).unwrap().place().id, "north-gate", "a place by its name");
    let early = options(Some("2020-01-01T00:00:00Z"), None);
    assert!(ViewerApp::open(&early).is_err(), "a time without data");
    let folder = ViewerOptions { input: Some(ViewerInput::File("..".into())), ..ViewerOptions::default() };
    assert!(ViewerApp::open(&folder).is_err(), "a folder is no recording");
    // a recording without a place, and one whose places have no map
    let header = json!({"schema": "om3-record-1", "places": [], "streams": []});
    let event = json!({"id": 1, "time": "2026-12-03T05:00:00Z", "kind": "event",
                       "data": make_event("stream_up", json!({"visit": null, "place": null}))});
    let empty = Replay::of_lines([header.to_string(), event.to_string()]).unwrap();
    let error = ViewerApp::of_replay("empty", empty, &ViewerOptions::default()).err().unwrap();
    assert_eq!(error.to_string(), "not_found: no place to show: there is none");
    let plain = Replay::open(fixtures().join("recordings/stretch-synthetic.ndjson")).unwrap();
    let first = plain.places().unwrap()[0].id.clone();
    assert_eq!(ViewerApp::of_replay("plain", plain, &ViewerOptions::default()).unwrap().place().id, first);
    // without a place asked for, the first one with something to draw from above: here a camera that stands somewhere
    let places = json!([
        {"id": "lane", "streams": ["lane-a"], "cameras": [{"stream": "lane-a"}]},
        {"id": "pad", "streams": ["pad-a"], "cameras": [{"stream": "pad-a", "x": 1.0, "y": 2.0}]},
    ]);
    let header = json!({"schema": "om3-record-1", "places": places, "streams": []});
    let lines = ["lane", "pad"].map(|place| {
        let now = json!({"place": place, "time": "2026-12-03T05:00:00Z", "objects": []});
        json!({"time": "2026-12-03T05:00:00Z", "kind": "now", "data": now}).to_string()
    });
    let two = Replay::of_lines(std::iter::once(header.to_string()).chain(lines)).unwrap();
    assert_eq!(ViewerApp::of_replay("two", two, &ViewerOptions::default()).unwrap().place().id, "pad");
    // a recording at an address that is not there
    let fake = FakeUnit::new();
    let _using = use_fake(&fake);
    let url = ViewerOptions {
        input: Some(ViewerInput::RecordingUrl("http://fake/nothing.ndjson".into())),
        ..ViewerOptions::default()
    };
    assert!(ViewerApp::open(&url).is_err());
}

fn parse_options(args: &[&str]) -> Result<ViewerOptions, String> {
    ViewerOptions::parse(args.iter().copied())
}

#[test]
fn the_arguments_of_the_viewer() {
    assert_eq!(ViewerInput::parse("yard.ndjson.gz"), ViewerInput::File("yard.ndjson.gz".into()));
    assert_eq!(
        ViewerInput::parse("https://x.test/a.ndjson"),
        ViewerInput::RecordingUrl("https://x.test/a.ndjson".into())
    );
    assert_eq!(ViewerInput::parse("http://unit:8130"), ViewerInput::Unit("http://unit:8130".into()));
    // a signed address is a recording too, and the scheme is in any case
    for recording in ["https://x.test/a.ndjson.gz?X-Amz-Signature=secret", "HTTPS://X.TEST/a.ndjson#part"] {
        assert_eq!(ViewerInput::parse(recording), ViewerInput::RecordingUrl(recording.into()));
    }
    assert_eq!(ViewerInput::parse("Http://unit:8130"), ViewerInput::Unit("Http://unit:8130".into()));
    assert_eq!(ViewerInput::parse("yard.ndjson?"), ViewerInput::File("yard.ndjson?".into()));
    let args = [
        "http://unit:8130",
        "--place",
        "weighbridge",
        "--camera",
        "cam-b",
        "--at",
        "-15m",
        "--visit",
        "v1",
        "--blocks",
        "14",
    ];
    let parsed = parse_options(&args).unwrap();
    assert_eq!(
        parsed,
        ViewerOptions {
            input: Some(ViewerInput::Unit("http://unit:8130".into())),
            place: Some("weighbridge".into()),
            camera: Some("cam-b".into()),
            at: Some("-15m".into()),
            visit: Some("v1".into()),
            blocks: 14,
            ..ViewerOptions::default()
        }
    );
    assert_eq!(parse_options(&[]).unwrap(), ViewerOptions::default());
    assert_eq!(parse_options(&["--place"]).unwrap_err(), "--place needs a value");
    assert_eq!(parse_options(&["--blocks", "many"]).unwrap_err(), "--blocks is a number of pixels");
    assert_eq!(parse_options(&["--speed", "2"]).unwrap_err(), "there is no option --speed");
    assert_eq!(parse_options(&["a.ndjson", "b.ndjson"]).unwrap_err(), "one recording or unit, not also b.ndjson");
    let moment = Moment::of(time("2026-12-03T06:57:00Z"), None, Some("cam-a"));
    assert!(moment.boxes.is_empty() && moment.camera.as_deref() == Some("cam-a"));
}

#[test]
fn dashboard_options_drives_the_same_scene_camera_and_selection_as_the_controls() {
    use pdigger_outdoors_viz::{BoxSource, CameraPreset, Layers, ViewLayout};
    let mut options = parse_options(&[
        "--view",
        "dashboard",
        "--stream",
        "cam-a",
        "--preset",
        "top",
        "--mode",
        "simple",
        "--area",
        "-25,-15,25,15",
        "--at",
        "2026-12-03T06:57:00Z",
        "--visit",
        "weighbridge-V000027",
        "--focus",
        "weighbridge-V000027,weighbridge-P000031",
    ])
    .unwrap();
    assert_eq!(options.mode, BoxSource::Simple);
    options.input = Some(ViewerInput::File(recording()));
    let mut app = ViewerApp::open(&options).unwrap();
    let mut h = Harness::new(1280.0, 720.0);
    h.frame(vec![], |ui| app.ui(ui));
    assert_eq!(app.layout(), ViewLayout::Dashboard);
    assert_eq!(app.chosen().len(), 2, "the same visit in both arguments is selected once");
    let top = app.orbit().unwrap();
    assert_eq!(top.pitch, std::f32::consts::FRAC_PI_2);
    assert_eq!(top.target, [0.0; 3]);
    h.frame(vec![key(Key::Num3), key(Key::R)], |ui| app.ui(ui));
    assert_eq!(app.layout(), ViewLayout::Scene);
    let oblique = app.orbit().unwrap();
    assert!(oblique.pitch < top.pitch);
    h.drag(pos2(350.0, 320.0), pos2(390.0, 347.0), |ui| app.ui(ui));
    assert_ne!(app.orbit().unwrap().yaw, oblique.yaw);
    h.scroll(pos2(400.0, 320.0), 40.0, |ui| app.ui(ui));
    assert!(app.orbit().unwrap().distance < oblique.distance);
    h.frame(vec![key(Key::T), key(Key::C)], |ui| app.ui(ui));
    assert_eq!(app.camera(), Some("cam-b"));
    assert_eq!(app.orbit().unwrap().pitch, top.pitch);
    assert_eq!(app.orbit().unwrap().target, top.target);
    h.frame(vec![key(Key::Num2)], |ui| app.ui(ui));
    assert_eq!(app.layout(), ViewLayout::Map);
    h.frame(vec![key(Key::Num1)], |ui| app.ui(ui));
    assert_eq!(app.layout(), ViewLayout::Dashboard);
    app.set_preset(CameraPreset::ThreeQuarter);
    let fewer = Layers {
        grid: false,
        zones: false,
        gates: false,
        cameras: false,
        objects: false,
        trails: false,
        labels: false,
    };
    app.set_layers(fewer);
    assert_eq!(app.layers(), fewer);
    let bare = h.frame(vec![], |ui| app.ui(ui));
    app.set_layers(Layers::default());
    assert!(h.frame(vec![], |ui| app.ui(ui)) > bare);
    for (flag, value) in [
        ("--area", "0,0,0,3"),
        ("--area", "0,0,NaN,1"),
        ("--area", "bad"),
        ("--view", "bad"),
        ("--preset", "bad"),
        ("--mode", "bad"),
    ] {
        assert!(parse_options(&[flag, value]).is_err());
    }
    for args in [["--view", "map"], ["--view", "3d"], ["--preset", "three"], ["--mode", "advanced"]] {
        assert!(parse_options(&args).is_ok());
    }
}

#[test]
fn the_native_menus_change_layers_camera_and_view_and_the_scene_rotates_while_a_key_is_held() {
    use pdigger_outdoors_viz::ViewLayout;
    let mut app = ViewerApp::open(&options(Some("2026-12-03T06:57:00Z"), None)).unwrap();
    let mut h = Harness::new(1360., 832.);
    h.frame(vec![], |ui| app.ui(ui));
    h.click_label("Layers", &mut app);
    h.click_label("Ground grid", &mut app);
    assert!(!app.layers().grid);
    h.click(pos2(840., 610.), |ui| app.ui(ui));
    h.click_label("Views", &mut app);
    h.click_label("3-D only", &mut app);
    assert_eq!(app.layout(), ViewLayout::Scene);
    h.click(pos2(840., 610.), |ui| app.ui(ui));
    h.click_label("Views", &mut app);
    h.click_label("Top view · north up", &mut app);
    let top = app.orbit().unwrap();
    h.frame(vec![key(Key::E)], |ui| app.ui(ui));
    h.frame(vec![], |ui| app.ui(ui));
    assert_ne!(app.orbit().unwrap().yaw, top.yaw);
    h.frame(
        vec![Input::Key { key: Key::E, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::NONE }],
        |ui| app.ui(ui),
    );
    h.click(pos2(840., 610.), |ui| app.ui(ui));
    h.click_label("Views", &mut app);
    h.click_label("Three-quarter view", &mut app);
    assert_ne!(app.orbit().unwrap().pitch, top.pitch);
    let another = app.streams().iter().find(|s| Some(s.id.as_str()) != app.camera()).unwrap();
    let (name, id) = (another.name.clone().unwrap_or_else(|| another.id.clone()), another.id.clone());
    h.click(pos2(840., 610.), |ui| app.ui(ui));
    h.click_label("Views", &mut app);
    h.click_label(&name, &mut app);
    assert_eq!(app.camera(), Some(id.as_str()));
    app.set_camera(Some(&id));
    assert_eq!(app.camera(), Some(id.as_str()));
    h.click(pos2(840., 610.), |ui| app.ui(ui));
    app.set_area(MapArea::new([-8., -7.], [25., 19.]));
    app.set_layout(ViewLayout::Scene);
    app.set_preset(pdigger_outdoors_viz::CameraPreset::ThreeQuarter);
    let home = app.orbit().unwrap();
    let start = pos2(330., 220.);
    let end = pos2(380., 250.);
    let secondary = |pos, pressed| Input::PointerButton {
        pos,
        button: PointerButton::Secondary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    h.frame(vec![Input::PointerMoved(start)], |ui| app.ui(ui));
    h.frame(vec![secondary(start, true)], |ui| app.ui(ui));
    h.frame(vec![Input::PointerMoved(end)], |ui| app.ui(ui));
    h.frame(vec![secondary(end, false)], |ui| app.ui(ui));
    assert_ne!(app.orbit().unwrap().target, home.target);
    h.time += 1.0; // A new physical gesture after the preceding drag and menu clicks.
    h.double_click(pos2(300., 310.), |ui| app.ui(ui));
    assert_eq!(app.orbit(), Some(home));
    app.set_layout(ViewLayout::Map);
    h.scroll(start, 80., |ui| app.ui(ui));
    h.time += 1.0;
    h.double_click(pos2(360., 330.), |ui| app.ui(ui));
}

#[test]
fn the_first_orbit_keystroke_and_a_scene_without_metric_dimensions_draw_normally() {
    use pdigger_outdoors_viz::ViewLayout;
    let mut app = ViewerApp::open(&options(Some("2026-12-03T06:57:00Z"), None)).unwrap();
    app.set_layout(ViewLayout::Scene);
    let mut h = Harness::new(1360., 832.);
    h.frame(vec![key(Key::E)], |ui| app.ui(ui));
    assert!(app.orbit().is_some());
    let place = Place::from_value(&json!({"id":"relative-yard","units":"relative"})).unwrap();
    let now = Now::from_value(
        &json!({"place":"relative-yard","objects":[{"id":"person","kind":"person","position":{"x":0.1,"y":0.2}}]}),
    )
    .unwrap();
    let mut camera = Orbit::framing(&place, Some(&now));
    assert!(
        h.frame(vec![], |ui| {
            SceneView::new(&place, Some(&now), &mut camera).show(ui);
        }) > 1
    );
}

#[test]
fn a_click_hits_the_visible_3d_solid_and_hidden_objects_cannot_be_picked() {
    use pdigger_outdoors_viz::Layers;
    let (_, place, now) = at_0657();
    let mut h = Harness::new(600.0, 400.0);
    let mut orbit = Orbit::top([16.0, 0.14, 0.0], 35.0);
    let mut view = Rect::NOTHING;
    h.frame(vec![], |ui| {
        view = SceneView::new(&place, Some(&now), &mut orbit).interact(ui).response.rect;
    });
    let at = orbit.project([16.0, 0.14, 2.0], view).unwrap().0;
    let mut picked = None;
    h.click(at, |ui| {
        let shown = SceneView::new(&place, Some(&now), &mut orbit).interact(ui);
        if shown.response.clicked() {
            picked = shown.hovered;
        }
    });
    assert_eq!(picked.as_deref(), Some("weighbridge-V000027"));
    h.frame(vec![Input::PointerMoved(at)], |ui| {
        let shown = SceneView::new(&place, Some(&now), &mut orbit)
            .layers(Layers { objects: false, ..Default::default() })
            .interact(ui);
        assert!(shown.hovered.is_none());
    });
    let before = orbit.target;
    orbit.pan(vec2(20.0, -8.0), view);
    assert_ne!(before, orbit.target);
    assert_eq!(orbit.target[2], 0.0);
}

// ---- the viewer of a unit -------------------------------------------------------------------------------------------
fn fake_unit() -> FakeUnit {
    let frames = api("frames.json")["items"].as_array().unwrap().clone();
    let path = api("visit-path.json")["points"].as_array().unwrap().clone();
    let moved: Vec<Value> = path
        .iter()
        .map(|p| {
            let mut p = p.clone();
            let t = time(p["time"].as_str().unwrap()).ms() + 85 * 60 * 1000;
            p["time"] = DateTime::from_ms(t).to_string().into();
            p
        })
        .collect();
    FakeUnit::builder()
        .recording(read_recording(recording()).unwrap())
        .frames("cam-a", &frames)
        .path("weighbridge-V000027", &moved)
        .build()
}

fn waited(app: &mut ViewerApp) {
    assert!(app.wait(Duration::from_secs(20)), "the unit answered");
}

#[test]
fn simple_mode_uses_snapshot_boxes_and_a_camera_change_removes_stale_pixels() {
    let fake = fake_unit();
    let options = ViewerOptions {
        at: Some("2026-12-03T06:57:00Z".into()),
        mode: pdigger_outdoors_viz::BoxSource::Simple,
        ..ViewerOptions::default()
    };
    let mut viewer = ViewerApp::of_unit(fake.options(), &options).unwrap();
    waited(&mut viewer);
    let first = viewer.moment().unwrap();
    assert_eq!(first.boxes, CameraBox::of_now(first.now.as_ref().unwrap(), "cam-a"));
    assert!(first.picture.is_some() && first.frame_time.is_none());
    viewer.set_camera(Some("cam-b"));
    assert!(viewer.moment().unwrap().picture.is_none());
    assert!(viewer.moment().unwrap().boxes.is_empty());
    viewer.set_camera(Some("cam-a"));
    waited(&mut viewer);
    assert_eq!(viewer.moment().unwrap().camera.as_deref(), Some("cam-a"));
    assert!(viewer.moment().unwrap().picture.is_some());
    viewer.step(0.4);
    waited(&mut viewer);
    assert!(viewer.moment().unwrap().time.ms() % 2000 != 0);
}

#[test]
fn the_viewer_of_a_unit_asks_it_from_a_thread() {
    let fake = fake_unit();
    let at = ViewerOptions { at: Some("2026-12-03T06:57:00Z".into()), blocks: 4, ..ViewerOptions::default() };
    let mut app = ViewerApp::of_unit(fake.options(), &at).unwrap();
    assert!(app.title().starts_with("Weighbridge · "), "{}", app.title());
    assert!(!app.is_live(), "a time was asked for: the history only");
    let (start, end) = app.bounds();
    assert_eq!((start, end), (time("2026-12-03T06:27:00Z"), time("2026-12-03T07:00:00Z")), "half an hour before");
    waited(&mut app);
    let moment = app.moment().unwrap();
    assert_eq!(moment.time, time("2026-12-03T06:57:00Z"));
    assert_eq!(moment.now.as_ref().unwrap().objects.len(), 3);
    assert_eq!(moment.boxes[0].area, [0.1, 0.42, 0.45, 0.71], "the box of the frame nearest to the time");
    assert_eq!(moment.picture.as_ref().unwrap().size, [16, 9], "its picture, decoded");
    assert!(moment.picture_time.is_some());
    // choosing: the way and, of a visit it does not hold, the report are asked for
    app.choose("weighbridge-V000027");
    app.choose("weighbridge-V000017");
    app.choose("weighbridge-V999999");
    waited(&mut app);
    assert!(app.report("weighbridge-V000017").is_some(), "asked for");
    assert!(app.status().unwrap().contains("not_found"), "{:?}", app.status());
    app.seek(time("2026-12-03T06:56:23Z"));
    let trails = app.trails();
    assert_eq!(trails.len(), 2, "{trails:?}");
    assert_eq!(trails[0].points.len(), 2, "the way of the truck up to the time shown");
    // a camera, then none, then the place's next
    app.next_camera();
    waited(&mut app);
    assert_eq!(app.moment().unwrap().camera.as_deref(), Some("cam-b"));
    app.set_camera(None);
    waited(&mut app);
    assert!(app.moment().unwrap().picture.is_none());
    app.next_camera();
    waited(&mut app);
    // drawn: the picture into a texture once, and the status
    let mut h = Harness::new(1280.0, 720.0);
    h.frame(vec![], |ui| app.ui(ui));
    h.frame(vec![], |ui| app.ui(ui));
    app.step(1.0);
    app.poll();
    // a visit asked for: its middle, an hour around it
    let visit = ViewerOptions { visit: Some("weighbridge-V000017".into()), ..ViewerOptions::default() };
    let mut around = ViewerApp::of_unit(fake.options(), &visit).unwrap();
    assert_eq!(around.time(), time("2026-12-03T05:32:41.150Z"), "05:31:20.250 to 05:34:02.050");
    assert_eq!(around.visits().iter().filter(|v| v.id() == "weighbridge-V000017").count(), 1);
    waited(&mut around);
    assert!(ViewerApp::of_unit(fake.options(), &ViewerOptions { place: Some("x".into()), ..at.clone() }).is_err());
    let unknown = ViewerOptions { visit: Some("weighbridge-V999999".into()), ..ViewerOptions::default() };
    assert!(ViewerApp::of_unit(fake.options(), &unknown).is_err());
}

#[test]
fn an_advancing_recording_follows_live_frames_while_a_stored_recording_opens_at_rest() {
    use pdigger_outdoors_sdk::Recording;
    let source = std::fs::read_to_string(recording()).unwrap();
    for state in ["replaying", "stored"] {
        let mut lines = source.lines();
        let mut header: Value = serde_json::from_str(lines.next().unwrap()).unwrap();
        header["places"][0]["live"] = false.into();
        for stream in header["streams"].as_array_mut().unwrap() {
            if stream["place"] == "weighbridge" {
                stream["state"] = state.into();
            }
        }
        let rows = std::iter::once(header.to_string()).chain(lines.map(str::to_owned));
        let recording = Recording::of_lines(rows).unwrap();
        let frames = api("frames.json")["items"].as_array().unwrap().clone();
        let fake = FakeUnit::builder().recording(recording).frames("cam-a", &frames).stored_frames(0).build();
        let mut app = ViewerApp::of_unit(fake.options(), &ViewerOptions::default()).unwrap();
        assert_eq!(app.is_live(), state == "replaying");
        if state == "replaying" {
            let now = time("2026-12-03T06:57:00.040Z");
            let until = Instant::now() + Duration::from_secs(3);
            while Instant::now() < until {
                app.poll();
                if app.moment().is_some_and(|m| m.frame_time.is_some_and(|t| t >= now) && m.picture.is_some()) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            assert!(app.moment().is_some_and(|m| m.frame_time.is_some() && m.picture.is_some()));
        }
    }
}

#[test]
fn the_viewer_follows_a_live_place() {
    let mut recording = read_recording(recording()).unwrap();
    let stored = recording.messages.len();
    // Timeline and camera readers consume independent streams. Queue the future
    // timeline on the fake so a camera waiting at EOF cannot consume its trigger.
    recording.messages.extend(messages(&[
        json!({"id": 1001, "time": "2026-12-03T07:00:02.4Z", "kind": "event",
            "data": make_event("arrived", json!({"time": "2026-12-03T07:00:02Z", "visit": "weighbridge-V000030"}))}),
        json!({"id": 1002, "time": "2026-12-03T07:00:02.5Z", "kind": "visit",
            "data": {"change": "opened", "visit": make_visit(json!({"id": "weighbridge-V000030",
                "start": "2026-12-03T07:00:02Z", "end": null}))}}),
        json!({"time": "2026-12-03T07:00:03Z", "kind": "now",
            "data": {"place": "weighbridge", "time": "2026-12-03T07:00:03Z", "objects": []}}),
    ]));
    let frames = api("frames.json")["items"].as_array().unwrap().clone();
    let fake =
        FakeUnit::builder().recording(recording).stored(stored).frames("cam-a", &frames).stored_frames(0).build();
    let mut app = ViewerApp::of_unit(fake.options(), &ViewerOptions::default()).unwrap();
    assert!(app.is_live() && app.is_playing(), "a live place is followed");
    app.set_camera(Some("camera-without-a-live-stream"));
    assert_eq!(app.camera(), Some("camera-without-a-live-stream"));
    app.set_camera(Some("cam-a"));
    app.play_pause();
    assert!(!app.is_playing(), "paused: it stops following");
    app.play_pause();
    let mut h = Harness::new(1280.0, 720.0);
    h.frame(vec![], |ui| app.ui(ui));
    app.step(-5.0);
    h.frame(vec![], |ui| app.ui(ui));
    app.play_pause();
    let deadline = Instant::now() + Duration::from_secs(20);
    while app.is_live() && Instant::now() < deadline {
        app.poll();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(!app.is_live(), "the live stream ended");
    assert_eq!(app.bounds().1, time("2026-12-03T07:00:03Z"), "a `now` moved the end on");
    app.advance(0.1);
    waited(&mut app);
    assert!(app.report("weighbridge-V000030").is_some(), "a visit that changed was asked for");
    app.seek(app.bounds().1);
    assert!(app.feed().lines().any(|l| l.visit.as_deref() == Some("weighbridge-V000030")));
    assert!(app.status().is_some());
}

#[test]
fn the_viewer_opens_units_by_their_address() {
    let fake = fake_unit();
    let _using = use_fake(&fake);
    let at = Some("2026-12-03T06:57:00Z".to_owned());
    let unit = ViewerOptions {
        input: Some(ViewerInput::Unit("http://fake.test:8130".into())),
        at: at.clone(),
        ..ViewerOptions::default()
    };
    let mut app = ViewerApp::open(&unit).unwrap();
    waited(&mut app);
    assert!(app.moment().unwrap().now.is_some());
    let usual = ViewerOptions { at, ..ViewerOptions::default() };
    assert!(ViewerApp::open(&usual).unwrap().title().contains("outdoors-orin.local"), "the usual address");
}

#[tokio::test]
async fn live_messages_for_a_viewer() {
    let fake = fake_unit();
    let client = OutdoorsClient::new(fake.options()).unwrap();
    let query = || LiveQuery::new().place("weighbridge").kinds(["now"]).since("2026-12-03T06:00:00Z");
    // read to the end: what is there now, and the stream's end
    let (messages, task) = live(client.clone(), query());
    task.await;
    let read: Vec<_> = messages.try_iter().collect();
    let kinds: Vec<String> =
        read.iter().map(|m| m.as_ref().map_or_else(|e| e.to_string(), |m| m.kind().to_owned())).collect();
    assert_eq!(kinds, ["now", "fake_exhausted: the live stream has nothing left to send"]);
    // nobody reads: it ends at the first message
    let (messages, task) = live(client.clone(), query());
    drop(messages);
    task.await;
    // asked to stop: it ends at once
    let (messages, task) = live_until(client, query(), std::future::ready(()));
    task.await;
    assert!(messages.try_iter().next().is_none());
}
