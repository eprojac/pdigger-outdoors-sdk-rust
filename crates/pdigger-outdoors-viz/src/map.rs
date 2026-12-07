//! [`MapView`]: a place from above, as the unit has it: its zones, gates and cameras, every vehicle and person where it
//! is, and the ways of chosen visits.

use egui::{Align2, Color32, FontId, Painter, Pos2, Rect, Response, Sense, Shape, Stroke, Ui, Vec2, pos2, vec2};
use pdigger_outdoors_sdk::{DateTime, Now, Path, Place, PlaceCamera, Stream, YardObject};

use crate::craft::Tokens;
use crate::look::{Chosen, DIM, GATE, PALE, PERSON, VEHICLE, ZONE, ZONE_EDGE, color_of};

/// How long, wide and tall a vehicle is drawn when neither the unit nor its type says (metres): a car's.
pub const VEHICLE_SIZE: [f64; 3] = [4.5, 1.8, 1.8];

/// How long, wide and tall vehicles of a type are drawn when the unit does not say (metres). The length and the width
/// are the unit's own, those it checks its answers with (docs/UNIT.md 6.3); the height is for the 3-D view.
pub const TYPE_SIZES: [(&str, [f64; 3]); 12] = [
    ("semi_trailer", [16.5, 2.5, 4.0]),
    ("straight_truck", [9.0, 2.5, 3.5]),
    ("pickup", [5.5, 1.8, 1.9]),
    ("car", [4.5, 1.8, 1.5]),
    ("utv", [3.0, 2.5, 1.9]),
    ("skid_steer", [3.5, 2.5, 2.0]),
    ("wheel_loader", [8.0, 2.5, 3.4]),
    ("tractor", [5.0, 2.5, 2.9]),
    ("forklift", [3.5, 2.5, 2.2]),
    ("other_machinery", [6.0, 2.5, 3.0]),
    ("freight_rail_wagon", [9.0, 2.5, 4.0]),
    ("locomotive", [9.0, 2.5, 4.3]),
];

/// How long, wide and tall a vehicle of a type that [`TYPE_SIZES`] does not know is drawn, as the unit takes it.
pub const OTHER_SIZE: [f64; 3] = [9.0, 2.5, 3.0];

/// The length, width and height a vehicle is drawn with: the unit's (`size_m`, when it gives a length and a width),
/// else its type's ([`TYPE_SIZES`]; a type it does not know: [`OTHER_SIZE`]), else, of no type, [`VEHICLE_SIZE`].
pub fn size_of(object: &YardObject) -> [f64; 3] {
    if let Some(size) = object.size_m.filter(|s| s[0] > 0.0 && s[1] > 0.0) {
        return size;
    }
    match object.type_.as_deref().filter(|t| !t.is_empty()) {
        Some(type_) => TYPE_SIZES.iter().find(|(t, _)| *t == type_).map_or(OTHER_SIZE, |(_, size)| *size),
        None => VEHICLE_SIZE,
    }
}

/// The colour of the `n`-th camera of a place: purple, yellow, red, blue, orange, teal (the colours of chosen visits
/// begin at blue).
pub fn camera_color(n: usize) -> Color32 {
    color_of(n + 3)
}

/// Layers shared by the overhead map and the perspective scene.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layers {
    /// Ground coordinate grid and map scale.
    pub grid: bool,
    /// Surveyed zone polygons.
    pub zones: bool,
    /// Gate lines and their posts.
    pub gates: bool,
    /// Camera positions, viewing directions and sight lines.
    pub cameras: bool,
    /// People and vehicles reported at this moment.
    pub objects: bool,
    /// Paths of selected visits.
    pub trails: bool,
    /// Place, camera and visit names.
    pub labels: bool,
}

impl Default for Layers {
    fn default() -> Self {
        Self { grid: true, zones: true, gates: true, cameras: true, objects: true, trails: true, labels: true }
    }
}

/// A stored camera belongs to a moment only within its recorded interval. Keep its original palette index.
pub(crate) fn cameras_at<'a>(
    place: &'a Place,
    streams: &'a [Stream],
    time: Option<DateTime>,
) -> impl Iterator<Item = (usize, &'a PlaceCamera)> {
    place.cameras.iter().enumerate().filter(move |(_, camera)| {
        let stream = streams.iter().find(|s| s.id == camera.stream);
        match (stream, time) {
            (Some(s), Some(t)) if s.state.as_deref() == Some("stored") => {
                s.start.zip(s.end).is_none_or(|(from, to)| from <= t && t <= to)
            }
            _ => true,
        }
    })
}

/// Whether a place's coordinates are metres (or not said: then they are taken as metres). In a place that is not, the
/// views draw every object as a dot and weigh none against another ([`placed`](crate::apart::placed)).
pub(crate) fn in_metres(place: &Place) -> bool {
    place.units.as_deref().is_none_or(|u| u == "m")
}

/// How far a camera's view is drawn, in the place's units: 30 % of what the place has drawn, from 4 to 30.
pub(crate) fn reach(place: &Place) -> f64 {
    let (min, max) = bounds(fixed_points(place)).unwrap_or(([0.0; 2], [30.0; 2]));
    ((max[0] - min[0]).max(max[1] - min[1]) * 0.3).clamp(4.0, 30.0)
}

/// The corners of what a place has drawn: zones, gates and cameras.
fn fixed_points(place: &Place) -> impl Iterator<Item = [f64; 2]> + '_ {
    let zones = place.zones.iter().flat_map(|z| z.polygon.iter().copied());
    let gates = place.gates.iter().flat_map(|g| g.line.iter().copied());
    zones.chain(gates).chain(place.cameras.iter().filter_map(spot))
}

/// Where a camera stands.
fn spot(camera: &PlaceCamera) -> Option<[f64; 2]> {
    Some([camera.x?, camera.y?])
}

/// The lower left and upper right corners of some points.
fn bounds(points: impl Iterator<Item = [f64; 2]>) -> Option<([f64; 2], [f64; 2])> {
    points.fold(None, |found, [x, y]| match found {
        None => Some(([x, y], [x, y])),
        Some((lo, hi)) => Some(([lo[0].min(x), lo[1].min(y)], [hi[0].max(x), hi[1].max(y)])),
    })
}

/// The fan of what a camera sees, from where it stands: 17 points along the edge of its view.
fn fan(camera: &PlaceCamera, reach: f64) -> Option<Vec<[f64; 2]>> {
    let [x, y] = spot(camera)?;
    let looks = camera.looks_deg.unwrap_or(0.0).to_radians();
    let half = (camera.fov_deg.unwrap_or(60.0) / 2.0).to_radians();
    let edge = (0..17).map(|i| {
        let a = looks - half + f64::from(i) * half / 8.0;
        [x + reach * a.cos(), y + reach * a.sin()]
    });
    Some(std::iter::once([x, y]).chain(edge).collect())
}

/// A vehicle seen from above, the unit's own shape (docs/UNIT.md 6.3), in the place's coordinates, its corners clockwise:
/// a rectangle of its length and width ([`size_of`]) turned to its heading, four corners: front left, front right, back
/// right, back left. Without a heading, never a rectangle that points nowhere: a regular octagon around where it is, as
/// wide as the vehicle (what it covers whichever way it lies), eight corners at 22.5° - k · 45°.
pub fn footprint(object: &YardObject) -> Option<Vec<[f64; 2]>> {
    let (x, y) = object.position()?;
    let [length, width, _] = size_of(object);
    let Some(heading) = object.heading_deg else {
        let r = width / 2.0 / std::f64::consts::FRAC_PI_8.cos();
        let corner = |k: u8| (std::f64::consts::FRAC_PI_8 * (1.0 - 2.0 * f64::from(k))).sin_cos();
        return Some((0..8).map(corner).map(|(s, c)| [x + r * c, y + r * s]).collect());
    };
    let (s, c) = heading.to_radians().sin_cos();
    let at = |u: f64, v: f64| [x + u * c - v * s, y + u * s + v * c];
    let (u, v) = (length / 2.0, width / 2.0);
    Some(vec![at(u, v), at(u, -v), at(-u, -v), at(-u, v)])
}

/// The part of a place a map shows, in the place's own units (metres when its `units` are `m`): its lower left and upper
/// right corners. The map fits it into its rectangle, keeping its shape: it shows at least this.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MapArea {
    /// The lower left corner (x, y).
    pub min: [f64; 2],
    /// The upper right corner (x, y).
    pub max: [f64; 2],
}

impl MapArea {
    /// From two corners.
    pub fn new(min: [f64; 2], max: [f64; 2]) -> MapArea {
        MapArea { min, max }
    }

    /// What a place has drawn (its zones, gates and cameras with what they see) and where the objects of `now` are, with
    /// a margin around them; 40 by 40 around the place's origin when there is nothing.
    pub fn of_place(place: &Place, now: Option<&Now>) -> MapArea {
        let reach = reach(place);
        let views = place.cameras.iter().filter_map(|c| fan(c, reach)).flatten();
        let objects = now.iter().flat_map(|n| &n.objects).filter_map(|o| o.position()).map(|(x, y)| [x, y]);
        let (min, max) = bounds(fixed_points(place).chain(views).chain(objects)).unwrap_or(([-20.0; 2], [20.0; 2]));
        let margin = ((max[0] - min[0]).max(max[1] - min[1]) * 0.08).max(2.0);
        MapArea::new([min[0] - margin, min[1] - margin], [max[0] + margin, max[1] + margin])
    }

    /// The middle.
    pub fn centre(&self) -> [f64; 2] {
        [(self.min[0] + self.max[0]) / 2.0, (self.min[1] + self.max[1]) / 2.0]
    }

    /// How this area lies in `rect`.
    pub fn fit(&self, rect: Rect) -> MapTransform {
        let [w, h] = [(self.max[0] - self.min[0]).max(1e-6), (self.max[1] - self.min[1]).max(1e-6)];
        let scale = (f64::from(rect.width()) / w).min(f64::from(rect.height()) / h) as f32;
        MapTransform { scale, centre: self.centre(), middle: rect.center() }
    }

    /// Moves the area with a drag of `delta` points in `rect` (not in an empty `rect`).
    pub fn pan(&mut self, delta: Vec2, rect: Rect) {
        let k = f64::from(self.fit(rect).scale);
        let (dx, dy) = (-f64::from(delta.x) / k, f64::from(delta.y) / k);
        self.become_in(MapArea::new([self.min[0] + dx, self.min[1] + dy], [self.max[0] + dx, self.max[1] + dy]), rect);
    }

    /// Shows `factor` times as much (less than 1: nearer), keeping the place's point at `about` where it is; not in an
    /// empty `rect`, nor nearer than a wider side of 0.001 or further than one of 10 000 000 (the place's units).
    pub fn zoom(&mut self, factor: f32, about: Pos2, rect: Rect) {
        let factor = f64::from(factor.clamp(0.05, 20.0));
        let [ax, ay] = self.fit(rect).to_place(about);
        let k = |v: f64, a: f64| a + (v - a) * factor;
        let zoomed = MapArea::new([k(self.min[0], ax), k(self.min[1], ay)], [k(self.max[0], ax), k(self.max[1], ay)]);
        let span = (zoomed.max[0] - zoomed.min[0]).max(zoomed.max[1] - zoomed.min[1]);
        if (factor < 1.0 && span < SPANS[0]) || (factor > 1.0 && span > SPANS[1]) {
            return;
        }
        self.become_in(zoomed, rect);
    }

    /// Becomes `other` when `rect` shows something and `other`'s corners are numbers.
    fn become_in(&mut self, other: MapArea, rect: Rect) {
        if rect.is_positive() && rect.is_finite() && other.min.iter().chain(&other.max).all(|v| v.is_finite()) {
            *self = other;
        }
    }
}

/// The narrowest and the widest area [`MapArea::zoom`] goes to: its wider side, in the place's units.
const SPANS: [f64; 2] = [1e-3, 1e7];

/// Where the place's points are on screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MapTransform {
    /// Points per unit of the place.
    pub scale: f32,
    /// The place's point in the middle of the map.
    pub centre: [f64; 2],
    /// The middle of the map on screen.
    pub middle: Pos2,
}

impl MapTransform {
    /// A point of the place on screen (y goes up in the place, down on screen).
    pub fn to_screen(&self, [x, y]: [f64; 2]) -> Pos2 {
        let k = f64::from(self.scale);
        self.middle + vec2(((x - self.centre[0]) * k) as f32, (-(y - self.centre[1]) * k) as f32)
    }

    /// A point of the screen in the place.
    pub fn to_place(&self, p: Pos2) -> [f64; 2] {
        let k = f64::from(self.scale.max(f32::EPSILON));
        let d = p - self.middle;
        [self.centre[0] + f64::from(d.x) / k, self.centre[1] - f64::from(d.y) / k]
    }
}

/// A visit's way, drawn on the map and in the 3-D scene: its points in the place's coordinates, oldest first.
#[derive(Debug, Clone, PartialEq)]
pub struct Trail {
    /// The visit.
    pub visit: String,
    /// Where it was.
    pub points: Vec<[f64; 2]>,
}

impl Trail {
    /// The way of a visit's path ([`OutdoorsClient::path`](pdigger_outdoors_sdk::OutdoorsClient::path)) up to a time
    /// (all of it without one).
    pub fn of_path(path: &Path, until: Option<DateTime>) -> Trail {
        let points = path.points.iter().filter(|p| until.is_none_or(|t| p.time <= t));
        Trail { visit: path.visit.clone(), points: points.filter_map(|p| Some([p.x?, p.y?])).collect() }
    }
}

/// What [`MapView::show`] gives back.
#[derive(Debug)]
pub struct MapResponse {
    /// The area's response (hover, clicks).
    pub response: Response,
    /// The visit (or, without one, the object) under the pointer.
    pub hovered: Option<String>,
}

/// A place from above, in its own coordinates (x to the right, y up): its zones as polygons with their names, its gates,
/// each camera as a dot with its view in its own colour ([`camera_color`]), every vehicle in the unit's own shape
/// ([`footprint`]: a rectangle pointing where it heads; an octagon when its heading is not known), never two on one spot
/// ([`placed`](crate::apart::placed)), every person as a dot, and the trails of chosen visits. Chosen visits are drawn in their colours with their
/// labels; the cameras that see one are joined to it by a line in their colour. Hovering names an object; dragging moves
/// the map, scrolling zooms, a double click shows the whole place again.
///
/// ```
/// # let ctx = egui::Context::default();
/// # ctx.run_ui(Default::default(), |ui| {
/// use pdigger_outdoors_sdk::Place;
/// use pdigger_outdoors_viz::{MapArea, MapView};
///
/// let place = Place::from_value(&serde_json::json!({"id": "weighbridge"})).unwrap();
/// let mut area = MapArea::of_place(&place, None);
/// let shown = MapView::new(&place, None, &mut area).show(ui);
/// assert!(shown.hovered.is_none());
/// # }).drop_without_applying_deltas();
/// ```
pub struct MapView<'a> {
    place: &'a Place,
    now: Option<&'a Now>,
    area: &'a mut MapArea,
    streams: &'a [Stream],
    chosen: &'a [Chosen],
    highlight: Option<&'a str>,
    trails: &'a [Trail],
    layers: Layers,
}

/// An object as it is drawn: its key (visit or id), whether it is a person, its outline on screen, its colour.
struct Drawn<'o> {
    key: String,
    object: &'o YardObject,
    outline: Vec<Pos2>,
    chosen: Option<&'o Chosen>,
}

impl<'a> MapView<'a> {
    /// A map of `place`, with what `now` says is there, showing `area`.
    pub fn new(place: &'a Place, now: Option<&'a Now>, area: &'a mut MapArea) -> Self {
        MapView { place, now, area, streams: &[], chosen: &[], highlight: None, trails: &[], layers: Layers::default() }
    }

    /// Draw the enabled layers.
    pub fn layers(mut self, layers: Layers) -> Self {
        self.layers = layers;
        self
    }

    /// The streams, for the cameras' names (their ids without them).
    pub fn streams(mut self, streams: &'a [Stream]) -> Self {
        self.streams = streams;
        self
    }

    /// Visits drawn in their colours, with their labels.
    pub fn chosen(mut self, chosen: &'a [Chosen]) -> Self {
        self.chosen = chosen;
        self
    }

    /// A visit outlined in white (the one under the pointer elsewhere).
    pub fn highlight(mut self, visit: Option<&'a str>) -> Self {
        self.highlight = visit;
        self
    }

    /// Ways to draw, in the colours of their visits.
    pub fn trails(mut self, trails: &'a [Trail]) -> Self {
        self.trails = trails;
        self
    }

    /// Takes the space left in `ui`, handles the gestures and paints.
    pub fn show(self, ui: &mut Ui) -> MapResponse {
        let (rect, response) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
        if response.dragged() {
            self.area.pan(response.drag_delta(), rect);
        }
        if let Some(pointer) = response.hover_pos() {
            let scroll = ui.input(|i| i.smooth_scroll_delta.y);
            if scroll != 0.0 {
                self.area.zoom((-scroll * 0.002).exp(), pointer, rect);
            }
        }
        if response.double_clicked() {
            *self.area = MapArea::of_place(self.place, self.now);
        }
        let hovered = self.paint(&ui.painter_at(rect), rect, response.hover_pos());
        MapResponse { response, hovered }
    }

    /// The name of a camera's stream.
    fn name_of(&self, stream: &'a str) -> &'a str {
        self.streams.iter().find(|s| s.id == stream).and_then(|s| s.name.as_deref()).unwrap_or(stream)
    }

    /// Paints into `rect`; returns the visit (or object) under `pointer`. An empty `rect` shows nothing.
    pub fn paint(&self, painter: &Painter, rect: Rect, pointer: Option<Pos2>) -> Option<String> {
        if !rect.is_positive() || !rect.is_finite() {
            return None;
        }
        let t = Tokens::get(painter.ctx());
        let tf = self.area.fit(rect);
        painter.rect_filled(rect, 0.0, t.viewport);
        if self.layers.grid && in_metres(self.place) {
            self.paint_grid(painter, rect, &tf);
        }
        let cameras =
            || cameras_at(self.place, self.streams, self.now.and_then(|n| n.time)).filter(|_| self.layers.cameras);
        let screen = |points: &[[f64; 2]]| points.iter().map(|p| tf.to_screen(*p)).collect::<Vec<Pos2>>();
        for zone in self.place.zones.iter().filter(|z| self.layers.zones && z.polygon.len() >= 3) {
            let ring = screen(&zone.polygon);
            painter.add(filled(&ring, ZONE.gamma_multiply(0.9)));
            painter.add(Shape::closed_line(ring, Stroke::new(1.5, ZONE_EDGE)));
        }
        for gate in self.place.gates.iter().filter(|g| self.layers.gates && g.line.len() >= 2) {
            painter.add(Shape::line(screen(&gate.line), Stroke::new(3.0, GATE)));
        }
        let reach = reach(self.place);
        for (n, camera) in cameras() {
            let Some(view) = fan(camera, reach) else { continue };
            let ring = screen(&view);
            painter.add(filled(&ring, camera_color(n).gamma_multiply(0.16)));
            painter.circle_filled(ring[0], 6.0, camera_color(n));
        }
        let lit = |key: &str| Some(key) == self.highlight;
        for trail in self.trails.iter().filter(|t| self.layers.trails && t.points.len() >= 2) {
            let color = Chosen::find(self.chosen, Some(&trail.visit)).map_or(DIM, |c| c.color);
            painter.add(Shape::line(screen(&trail.points), Stroke::new(3.0, color)));
        }
        let drawn = if self.layers.objects { self.drawn(&tf) } else { Vec::new() };
        // the cameras that see a chosen object, joined to it by a line in their colour
        for d in drawn.iter().filter(|d| d.chosen.is_some()) {
            let centre = d.outline.iter().fold(Vec2::ZERO, |sum, p| sum + p.to_vec2()) / d.outline.len() as f32;
            for (n, camera) in cameras() {
                if let Some(at) = spot(camera).filter(|_| d.object.cameras.contains(&camera.stream)) {
                    let line = [tf.to_screen(at), centre.to_pos2()];
                    painter.line_segment(line, Stroke::new(2.0, camera_color(n).gamma_multiply(0.8)));
                }
            }
        }
        let hovered = pointer.and_then(|p| drawn.iter().rev().find(|d| hit(d, p)).map(|d| d.key.clone()));
        for d in &drawn {
            let color =
                d.chosen.map_or(if d.object.kind.as_deref() == Some("person") { PERSON } else { VEHICLE }, |c| c.color);
            let edge = if lit(&d.key) || hovered.as_deref() == Some(d.key.as_str()) { 3.0 } else { 1.5 };
            if d.outline.len() == 1 {
                painter.circle(d.outline[0], 5.0, color, Stroke::new(edge, Color32::WHITE));
                continue;
            }
            painter.add(filled(&d.outline, color.gamma_multiply(0.85)));
            painter.add(Shape::closed_line(d.outline.clone(), Stroke::new(edge, Color32::WHITE)));
            if d.object.heading_deg.is_none() {
                continue; // an octagon: it points nowhere
            }
            // an arrow at the front, the way it heads
            let (front, back) = (d.outline[0].lerp(d.outline[1], 0.5), d.outline[2].lerp(d.outline[3], 0.5));
            let (along, wide) = ((front - back).normalized(), (d.outline[0] - d.outline[1]).length());
            let base = front - along * (wide * 0.55).min((front - back).length() * 0.3);
            let side = along.rot90() * wide * 0.3;
            painter.add(Shape::convex_polygon(vec![front, base + side, base - side], Color32::WHITE, Stroke::NONE));
        }
        let mut taken = Vec::new();
        for d in drawn
            .iter()
            .filter(|d| self.layers.labels && (d.chosen.is_some() || hovered.as_deref() == Some(d.key.as_str())))
        {
            let top = d.outline.iter().fold(pos2(0.0, f32::INFINITY), |a, p| if p.y < a.y { *p } else { a });
            let x = d.outline.iter().map(|p| p.x).sum::<f32>() / d.outline.len() as f32;
            let (text, color) = match d.chosen {
                Some(c) => (c.label.clone(), c.color),
                None => (format!("{} {}", crate::look::object_facts(d.object), d.key), Color32::WHITE),
            };
            crate::look::place_label(painter, rect, &mut taken, pos2(x, top.y), &text, color, 12.5);
        }
        if self.layers.labels {
            for zone in self.place.zones.iter().filter(|z| self.layers.zones && z.polygon.len() >= 3) {
                let ring = screen(&zone.polygon);
                let x = ring.iter().map(|p| p.x).sum::<f32>() / ring.len() as f32;
                let top = ring.iter().map(|p| p.y).fold(f32::INFINITY, f32::min);
                crate::look::place_label(
                    painter,
                    rect,
                    &mut taken,
                    pos2(x, top),
                    zone.name.as_deref().unwrap_or(&zone.id),
                    PALE,
                    12.0,
                );
            }
            for gate in self.place.gates.iter().filter(|g| self.layers.gates && g.line.len() >= 2) {
                crate::look::place_label(
                    painter,
                    rect,
                    &mut taken,
                    tf.to_screen(gate.line[0]),
                    gate.name.as_deref().unwrap_or(&gate.id),
                    GATE,
                    11.0,
                );
            }
            for (n, camera) in cameras() {
                if let Some(at) = spot(camera) {
                    crate::look::place_label(
                        painter,
                        rect,
                        &mut taken,
                        tf.to_screen(at),
                        self.name_of(&camera.stream),
                        camera_color(n),
                        11.0,
                    );
                }
            }
        }
        if self.layers.grid && in_metres(self.place) {
            self.paint_scale(painter, rect, &tf);
        }
        hovered
    }

    /// The objects that have a place on the map, a vehicle in its own shape and none over another
    /// ([`placed`](crate::apart::placed)), the chosen ones last (on top).
    fn drawn(&self, tf: &MapTransform) -> Vec<Drawn<'a>> {
        let mut drawn: Vec<Drawn<'a>> = Vec::new();
        for p in crate::apart::placed(self.now, in_metres(self.place)) {
            let key = p.object.visit.clone().unwrap_or_else(|| p.object.id.clone());
            let outline = p.outline.as_deref().unwrap_or(std::slice::from_ref(&p.at));
            let outline = outline.iter().map(|c| tf.to_screen(*c)).collect();
            drawn.push(Drawn { chosen: Chosen::find(self.chosen, Some(&key)), key, object: p.object, outline });
        }
        drawn.sort_by_key(|d| d.chosen.is_some());
        drawn
    }

    /// Lines every so many units, at least 24 points apart.
    fn paint_grid(&self, painter: &Painter, rect: Rect, tf: &MapTransform) {
        let step = nice(24.0 / f64::from(tf.scale.max(1e-6)));
        let stroke = Stroke::new(1.0, Color32::from_white_alpha(12));
        let [x0, y1] = tf.to_place(rect.left_top());
        let [x1, y0] = tf.to_place(rect.right_bottom());
        for x in grid((x0 / step).ceil(), (x1 / step).floor(), step) {
            let sx = tf.to_screen([x, 0.0]).x;
            painter.line_segment([pos2(sx, rect.top()), pos2(sx, rect.bottom())], stroke);
        }
        for y in grid((y0 / step).ceil(), (y1 / step).floor(), step) {
            let sy = tf.to_screen([0.0, y]).y;
            painter.line_segment([pos2(rect.left(), sy), pos2(rect.right(), sy)], stroke);
        }
    }

    /// A bar of a round length in the lower left corner, with its length.
    fn paint_scale(&self, painter: &Painter, rect: Rect, tf: &MapTransform) {
        let length = nice(110.0 / f64::from(tf.scale.max(1e-6)));
        let a = rect.left_bottom() + vec2(14.0, -16.0);
        let b = a + vec2((length * f64::from(tf.scale)) as f32, 0.0);
        painter.line_segment([a, b], Stroke::new(3.0, DIM));
        let unit = if in_metres(self.place) { "m" } else { "units" };
        let text = format!("{} {unit}", pdigger_outdoors_sdk::text::fmt(length, usize::from(length < 1.0)));
        painter.text(b + vec2(8.0, 0.0), Align2::LEFT_CENTER, text, FontId::proportional(12.0), DIM);
    }
}

/// `k · step` for the whole numbers `k` from `first` to `last`, at most 1000 of them; none when one is not a number.
pub(crate) fn grid(first: f64, last: f64, step: f64) -> impl Iterator<Item = f64> {
    let numbers = first.is_finite() && last.is_finite() && step.is_finite();
    let count = if numbers { (last - first + 1.0).clamp(0.0, 1000.0) as u16 } else { 0 };
    (0..count).map(move |i| (first + f64::from(i)) * step)
}

/// The first of 1, 2 and 5 times a power of ten that is at least `at_least`.
pub fn nice(at_least: f64) -> f64 {
    let power = 10f64.powf(at_least.max(1e-9).log10().floor());
    [1.0, 2.0, 5.0, 10.0].iter().map(|k| k * power).find(|v| *v >= at_least * 0.999_999).unwrap_or(10.0 * power)
}

/// A filled polygon: convex ones at once, others as a fan of triangles from their first corner (zones are simple
/// polygons; a fan fills them well enough for a map).
fn filled(points: &[Pos2], color: Color32) -> Shape {
    let mut mesh = egui::Mesh::default();
    for p in points {
        mesh.colored_vertex(*p, color);
    }
    for i in 1..points.len().saturating_sub(1) {
        mesh.add_triangle(0, i as u32, i as u32 + 1);
    }
    Shape::mesh(mesh)
}

/// Whether `p` is on a drawn object: inside a vehicle's outline, or near a person's dot.
fn hit(d: &Drawn, p: Pos2) -> bool {
    if d.outline.len() == 1 {
        return d.outline[0].distance(p) <= 8.0;
    }
    polygon_contains(&d.outline, p)
}

pub(crate) fn polygon_contains(points: &[Pos2], p: Pos2) -> bool {
    let mut inside = false;
    for (i, a) in points.iter().enumerate() {
        let b = points[(i + points.len() - 1) % points.len()];
        if (a.y > p.y) != (b.y > p.y) && p.x < (b.x - a.x) * (p.y - a.y) / (b.y - a.y) + a.x {
            inside = !inside;
        }
    }
    inside
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stored_camera_appears_only_inside_its_recorded_interval() {
        let place =
            Place::from_value(&serde_json::json!({"id":"yard","cameras":[{"stream":"s","x":1,"y":2}]})).unwrap();
        let from = "2026-12-03T06:57:00Z";
        let until = "2026-12-03T07:00:00Z";
        let camera =
            Stream::from_value(&serde_json::json!({"id":"s","state":"stored","from":from,"to":until})).unwrap();
        let streams = [camera];
        assert_eq!(cameras_at(&place, &streams, None).count(), 1);
        assert_eq!(cameras_at(&place, &[], Some(DateTime::parse(from).unwrap())).count(), 1);
        assert_eq!(cameras_at(&place, &streams, Some(DateTime::parse(from).unwrap())).count(), 1);
        assert_eq!(cameras_at(&place, &streams, Some(DateTime::parse("2026-12-03T07:00:01Z").unwrap())).count(), 0);
    }

    #[test]
    fn round_lengths() {
        assert_eq!(
            [nice(0.3), nice(1.0), nice(1.5), nice(3.0), nice(7.0), nice(42.0)],
            [0.5, 1.0, 2.0, 5.0, 10.0, 50.0]
        );
        assert!(nice(0.0) > 0.0);
    }

    #[test]
    fn areas_fit_move_and_zoom() {
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 200.0));
        let mut area = MapArea::new([0.0, 0.0], [10.0, 10.0]);
        let tf = area.fit(rect);
        assert_eq!(tf.scale, 20.0);
        assert_eq!(tf.to_screen([5.0, 5.0]), rect.center());
        assert_eq!(tf.to_screen([0.0, 0.0]), pos2(100.0, 200.0));
        assert_eq!(tf.to_place(pos2(300.0, 0.0)), [10.0, 10.0]);
        area.pan(vec2(20.0, 20.0), rect);
        assert_eq!(area, MapArea::new([-1.0, 1.0], [9.0, 11.0]));
        area.zoom(0.5, rect.center(), rect);
        assert_eq!(area, MapArea::new([1.5, 3.5], [6.5, 8.5]));
    }

    #[test]
    fn an_empty_rect_or_no_number_leaves_the_area_and_zooms_end() {
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 200.0));
        let empty = Rect::from_min_size(pos2(5.0, 5.0), vec2(0.0, 0.0));
        let mut area = MapArea::new([0.0, 0.0], [10.0, 10.0]);
        area.pan(vec2(20.0, 20.0), empty);
        area.zoom(0.5, pos2(5.0, 5.0), empty);
        area.pan(vec2(f32::NAN, 0.0), rect);
        area.zoom(f32::NAN, rect.center(), rect);
        assert_eq!(area, MapArea::new([0.0, 0.0], [10.0, 10.0]));
        let span = |a: &MapArea| (a.max[0] - a.min[0]).max(a.max[1] - a.min[1]);
        (0..100).for_each(|_| area.zoom(0.05, rect.center(), rect));
        let nearest = span(&area);
        assert!(nearest >= SPANS[0], "{area:?}");
        area.zoom(2.0, rect.center(), rect);
        assert!(span(&area) > nearest, "and out again");
        (0..100).for_each(|_| area.zoom(20.0, rect.center(), rect));
        assert!(span(&area) <= SPANS[1], "{area:?}");
    }

    #[test]
    fn grid_lines_end() {
        assert_eq!(grid(-1.0, 2.0, 0.5).collect::<Vec<_>>(), [-0.5, 0.0, 0.5, 1.0]);
        assert_eq!(grid(0.0, 1e300, 1.0).count(), 1000);
        assert_eq!(
            grid(f64::NEG_INFINITY, 0.0, 1.0).chain(grid(0.0, f64::NAN, 1.0)).chain(grid(3.0, 2.0, 1.0)).count(),
            0
        );
        // far from the origin a step of 5 is lost in rounding (x + 5 == x): the map is painted all the same
        let place = Place::from_value(&serde_json::json!({"id": "far"})).unwrap();
        let mut area = MapArea::new([1e17, 0.0], [1e17 + 64.0, 10.0]);
        let (ctx, mut hovered) = (egui::Context::default(), Some(String::new()));
        ctx.run_ui(Default::default(), |ui| {
            let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 200.0));
            MapView::new(&place, None, &mut area).paint(&ui.painter_at(rect), rect, None);
            let map = MapView::new(&place, None, &mut area);
            hovered = map.paint(&ui.painter_at(Rect::NOTHING), Rect::NOTHING, Some(pos2(1.0, 1.0)));
        })
        .drop_without_applying_deltas();
        assert!(hovered.is_none(), "an empty rect shows nothing");
    }
}
