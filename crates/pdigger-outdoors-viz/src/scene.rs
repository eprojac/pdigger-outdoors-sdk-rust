//! [`SceneView`]: a place in 3-D, seen through an [`Orbit`] and painted with egui's painter (no GPU needed): the ground,
//! the zones, the cameras on their posts, every vehicle as a box (an eight-sided block when its heading is not known),
//! never two on one spot, every person, and the ways of chosen visits.

use egui::{Color32, Mesh, Painter, Pos2, Rect, Response, Sense, Shape, Stroke, Ui, Vec2};
use pdigger_outdoors_sdk::{Now, Place, Stream};

use crate::apart::{Placed, placed};
use crate::craft::Tokens;
use crate::look::{Chosen, DIM, GATE, PALE, PERSON, VEHICLE, ZONE, ZONE_EDGE};
use crate::map::{Layers, MapArea, MapResponse, Trail, camera_color, cameras_at, size_of};

type V3 = [f32; 3];

fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn scale(a: V3, k: f32) -> V3 {
    [a[0] * k, a[1] * k, a[2] * k]
}

fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn normalize(a: V3) -> V3 {
    let n = dot(a, a).sqrt();
    if n > 0.0 { scale(a, 1.0 / n) } else { a }
}

/// A point of the place's ground, `z` above it.
fn at([x, y]: [f64; 2], z: f32) -> V3 {
    [x as f32, y as f32, z]
}

/// A person: a box this wide and this tall (metres).
pub const PERSON_SIZE: [f32; 2] = [0.5, 1.75];

/// Where a 3-D view looks from: it orbits a point of the place (z up).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Orbit {
    /// The point looked at.
    pub target: V3,
    /// Angle about z, radians (0: looking from +x).
    pub yaw: f32,
    /// Elevation, radians (π/2: from above).
    pub pitch: f32,
    /// Distance from the target, in the place's units.
    pub distance: f32,
    /// Vertical field of view, radians.
    pub fov_y: f32,
}

impl Default for Orbit {
    fn default() -> Self {
        Orbit { target: [0.0; 3], yaw: -2.0, pitch: 0.62, distance: 60.0, fov_y: 0.8 }
    }
}

/// Points nearer than this to the eye are not drawn.
const NEAR: f32 = 0.05;

impl Orbit {
    /// Looking straight down on `target` from `distance`.
    pub fn top(target: V3, distance: f32) -> Orbit {
        Orbit {
            target,
            yaw: -std::f32::consts::FRAC_PI_2,
            pitch: std::f32::consts::FRAC_PI_2,
            distance,
            ..Orbit::default()
        }
    }

    /// The usual view of a place: from the south-west and above, the place's area ([`MapArea::of_place`]) in the middle.
    pub fn framing(place: &Place, now: Option<&Now>) -> Orbit {
        Orbit::of_area(&MapArea::of_place(place, now))
    }

    /// The usual view of a part of a place: from the south-west and above, `area` in the middle.
    pub fn of_area(area: &MapArea) -> Orbit {
        let [cx, cy] = area.centre();
        let size = (area.max[0] - area.min[0]).max(area.max[1] - area.min[1]) as f32;
        Orbit { target: [cx as f32, cy as f32, 0.0], distance: (size * 1.05).clamp(5.0, 2000.0), ..Orbit::default() }
    }

    /// The eye's position.
    pub fn eye(&self) -> V3 {
        let (c, s) = (self.pitch.cos(), self.pitch.sin());
        add(self.target, scale([c * self.yaw.cos(), c * self.yaw.sin(), s], self.distance))
    }

    /// Right, up and forward unit vectors.
    fn basis(&self) -> (V3, V3, V3) {
        let forward = normalize(sub(self.target, self.eye()));
        // Yaw also defines east on screen when looking exactly down.
        let right = [-self.yaw.sin(), self.yaw.cos(), 0.0];
        (right, cross(right, forward), forward)
    }

    /// A point of the place on screen in `rect`, with its depth; `None` behind the eye.
    pub fn project(&self, p: V3, rect: Rect) -> Option<(Pos2, f32)> {
        let (right, up, forward) = self.basis();
        let d = sub(p, self.eye());
        let z = dot(d, forward);
        if z < NEAR {
            return None;
        }
        let focal = rect.height() * 0.5 / (self.fov_y * 0.5).tan();
        Some((rect.center() + Vec2::new(dot(d, right), -dot(d, up)) * (focal / z), z))
    }

    /// Turns the view by a pointer drag of `delta` points.
    pub fn orbit(&mut self, delta: Vec2) {
        self.yaw -= delta.x * 0.01;
        self.pitch = (self.pitch + delta.y * 0.01).clamp(0.05, 1.55);
    }

    /// Moves the eye nearer (positive `scroll`) or further.
    pub fn zoom(&mut self, scroll: f32) {
        self.distance = (self.distance * (-scroll * 0.002).exp()).clamp(2.0, 5000.0);
    }

    /// Moves the target along the ground in screen coordinates (shift-drag or secondary drag).
    pub fn pan(&mut self, delta: Vec2, rect: Rect) {
        let units = 2.0 * self.distance * (self.fov_y * 0.5).tan() / rect.height().max(1.0);
        let (s, c) = self.yaw.sin_cos();
        let along = delta.y / self.pitch.sin().max(0.1);
        self.target[0] += units * (s * delta.x - c * along);
        self.target[1] += units * (-c * delta.x - s * along);
    }
}

/// One shaded face of a box, for back-to-front painting.
struct Face {
    depth: f32,
    shape: Shape,
}

/// The faces of a block on the ground: its corners there (clockwise seen from above, as
/// [`footprint`](crate::map::footprint) gives them: four of a box, eight of an octagon), its height, its colour and its
/// edge. Every face is wound so that its normal points out of the block.
fn box_faces(corners: &[V3], height: f32, orbit: &Orbit, rect: Rect, color: Color32, edge: Stroke) -> Vec<Face> {
    let top: Vec<V3> = corners.iter().map(|c| add(*c, [0.0, 0.0, height])).collect();
    let mut faces = vec![top.iter().rev().copied().collect::<Vec<V3>>(), corners.to_vec()];
    for i in 0..corners.len() {
        let j = (i + 1) % corners.len();
        faces.push(vec![corners[i], top[i], top[j], corners[j]]);
    }
    faces.into_iter().filter_map(|corners| face(&corners, orbit, rect, color, edge)).collect()
}

/// A flat face (convex, three corners or more) that faces the eye, shaded by the light from above.
fn face(corners: &[V3], orbit: &Orbit, rect: Rect, base: Color32, edge: Stroke) -> Option<Face> {
    let last = corners[corners.len() - 1];
    let normal = normalize(cross(sub(corners[1], corners[0]), sub(last, corners[0])));
    if dot(normal, sub(orbit.eye(), corners[0])) <= 0.0 {
        return None;
    }
    let projected = corners.iter().map(|v| orbit.project(*v, rect)).collect::<Option<Vec<(Pos2, f32)>>>()?;
    let depth = projected.iter().map(|(_, z)| z).sum::<f32>() / projected.len() as f32;
    let shade = 0.55 + 0.45 * dot(normal, normalize([0.3, -0.5, 1.0])).abs();
    let fill = Color32::from_rgba_premultiplied(
        (f32::from(base.r()) * shade) as u8,
        (f32::from(base.g()) * shade) as u8,
        (f32::from(base.b()) * shade) as u8,
        base.a(),
    );
    let points: Vec<Pos2> = projected.iter().map(|(p, _)| *p).collect();
    Some(Face { depth, shape: Shape::convex_polygon(blunt(&points)?, fill, edge) })
}

/// A closed outline on screen (a projected face, a zone) as egui should paint it: `None` for a sliver thinner than
/// about a quarter of a point (a face seen almost edge-on) or no outline (under three corners, one spot, no numbers),
/// else its corners with the ones sharper than about 25° cut off: egui's anti-aliasing moves a corner out along its
/// mitre without a limit, a thin spike out of a sharp corner. (The same as the pDigger Factory SDK's viewer.)
pub fn blunt(points: &[Pos2]) -> Option<Vec<Pos2>> {
    let n = points.len();
    let edge = |i: usize| points[(i + 1) % n] - points[i];
    let twice_area: f32 = (0..n).map(|i| points[i].x * edge(i).y - points[i].y * edge(i).x).sum();
    let longest = (0..n).map(|i| edge(i).length()).fold(0.0, f32::max);
    if n < 3 || longest <= 0.0 || !twice_area.is_finite() || twice_area.abs() < 0.5 * longest {
        return None;
    }
    let mut out = Vec::with_capacity(2 * n);
    for (i, &p) in points.iter().enumerate() {
        let (a, b) = (points[(i + n - 1) % n] - p, edge(i));
        let (la, lb) = (a.length(), b.length());
        if a.dot(b) > 0.9 * la * lb {
            let cut = (0.25 * la.min(lb)).min(1.0);
            out.extend([p + a * (cut / la), p + b * (cut / lb)]);
        } else {
            out.push(p);
        }
    }
    Some(out)
}

/// A place in 3-D: the ground with a grid, the zones on it, the gates, each camera on a post of its height with what it
/// sees on the ground in its colour, every vehicle as a box of its length, width and height pointing where it heads (an
/// eight-sided block as wide as it is when its heading is not known), never two on one spot ([`placed`]), every person
/// as a slim box, and the ways of chosen visits. Chosen visits are drawn in their colours with their labels. Drag to
/// orbit, scroll to zoom, double-click to frame the place again.
///
/// ```
/// # let ctx = egui::Context::default();
/// # ctx.run_ui(Default::default(), |ui| {
/// use pdigger_outdoors_sdk::Place;
/// use pdigger_outdoors_viz::{Orbit, SceneView};
///
/// let place = Place::from_value(&serde_json::json!({"id": "weighbridge"})).unwrap();
/// let mut orbit = Orbit::framing(&place, None);
/// SceneView::new(&place, None, &mut orbit).show(ui);
/// # }).drop_without_applying_deltas();
/// ```
pub struct SceneView<'a> {
    place: &'a Place,
    now: Option<&'a Now>,
    orbit: &'a mut Orbit,
    chosen: &'a [Chosen],
    highlight: Option<&'a str>,
    trails: &'a [Trail],
    streams: &'a [Stream],
    layers: Layers,
}

impl<'a> SceneView<'a> {
    /// A view of `place`, with what `now` says is there, through `orbit`.
    pub fn new(place: &'a Place, now: Option<&'a Now>, orbit: &'a mut Orbit) -> Self {
        SceneView {
            place,
            now,
            orbit,
            chosen: &[],
            highlight: None,
            trails: &[],
            streams: &[],
            layers: Layers::default(),
        }
    }

    /// Camera names and recorded time ranges.
    pub fn streams(mut self, streams: &'a [Stream]) -> Self {
        self.streams = streams;
        self
    }

    /// Draw the enabled layers.
    pub fn layers(mut self, layers: Layers) -> Self {
        self.layers = layers;
        self
    }

    /// Visits drawn in their colours, with their labels.
    pub fn chosen(mut self, chosen: &'a [Chosen]) -> Self {
        self.chosen = chosen;
        self
    }

    /// A visit outlined in white.
    pub fn highlight(mut self, visit: Option<&'a str>) -> Self {
        self.highlight = visit;
        self
    }

    /// Ways to draw on the ground, in the colours of their visits.
    pub fn trails(mut self, trails: &'a [Trail]) -> Self {
        self.trails = trails;
        self
    }

    /// Takes the space left in `ui`, handles the gestures and paints.
    pub fn show(self, ui: &mut Ui) -> Response {
        self.interact(ui).response
    }

    /// Draws the scene and returns the frontmost visible visit under the pointer.
    pub fn interact(self, ui: &mut Ui) -> MapResponse {
        let (rect, response) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
        if response.dragged_by(egui::PointerButton::Secondary)
            || (response.dragged() && ui.input(|i| i.modifiers.shift))
        {
            self.orbit.pan(response.drag_delta(), rect);
        } else if response.dragged() {
            self.orbit.orbit(response.drag_delta());
        }
        if response.hovered() {
            let scroll = ui.input(|i| i.smooth_scroll_delta.y);
            if scroll != 0.0 {
                self.orbit.zoom(scroll);
            }
        }
        if response.double_clicked() {
            *self.orbit = Orbit::framing(self.place, self.now);
        }
        let hovered = self.paint_at(&ui.painter_at(rect), rect, response.hover_pos());
        MapResponse { response, hovered }
    }

    /// Paints into `rect` (nothing into an empty one).
    pub fn paint(&self, painter: &Painter, rect: Rect) {
        self.paint_at(painter, rect, None);
    }

    fn paint_at(&self, painter: &Painter, rect: Rect, pointer: Option<Pos2>) -> Option<String> {
        if !rect.is_positive() || !rect.is_finite() {
            return None;
        }
        let orbit = *self.orbit;
        let t = Tokens::get(painter.ctx());
        painter.rect_filled(rect, 0.0, t.viewport);
        let project = |p: V3| orbit.project(p, rect).map(|(p, _)| p);
        let line = |points: &[V3], stroke: Stroke| {
            let on: Vec<Pos2> = points.iter().filter_map(|p| project(*p)).collect();
            if on.len() == points.len() {
                painter.add(Shape::line(on, stroke));
            }
        };
        let area = MapArea::of_place(self.place, self.now);
        let step = crate::map::nice((area.max[0] - area.min[0]).max(area.max[1] - area.min[1]) / 12.0);
        let grid = Stroke::new(1.0, Color32::from_white_alpha(14));
        let (lo, hi) = (area.min.map(|v| (v / step).floor()), area.max.map(|v| (v / step).ceil()));
        let (from, to) = (lo.map(|k| k * step), hi.map(|k| k * step));
        for x in crate::map::grid(lo[0], hi[0], step).filter(|_| self.layers.grid && crate::map::in_metres(self.place))
        {
            line(&[at([x, from[1]], 0.0), at([x, to[1]], 0.0)], grid);
        }
        for y in crate::map::grid(lo[1], hi[1], step).filter(|_| self.layers.grid && crate::map::in_metres(self.place))
        {
            line(&[at([from[0], y], 0.0), at([to[0], y], 0.0)], grid);
        }
        for zone in self.place.zones.iter().filter(|z| self.layers.zones && z.polygon.len() >= 3) {
            let ring: Vec<Pos2> = zone.polygon.iter().filter_map(|p| project(at(*p, 0.02))).collect();
            if ring.len() == zone.polygon.len()
                && let Some(edge) = blunt(&ring)
            {
                let mut mesh = Mesh::default();
                ring.iter().for_each(|p| mesh.colored_vertex(*p, ZONE.gamma_multiply(0.85)));
                (1..ring.len() - 1).for_each(|i| mesh.add_triangle(0, i as u32, i as u32 + 1));
                painter.add(Shape::mesh(mesh));
                painter.add(Shape::closed_line(edge, Stroke::new(1.5, ZONE_EDGE)));
            }
        }
        let mut names = Vec::new();
        for gate in self.place.gates.iter().filter(|g| self.layers.gates && g.line.len() >= 2) {
            line(&gate.line.iter().map(|p| at(*p, 0.05)).collect::<Vec<_>>(), Stroke::new(3.0, GATE));
            for end in [gate.line[0], gate.line[gate.line.len() - 1]] {
                line(&[at(end, 0.0), at(end, 1.2)], Stroke::new(2.0, GATE));
            }
            if let Some(position) = project(at(gate.line[0], 1.5)) {
                names.push((position, gate.name.as_deref().unwrap_or(&gate.id), GATE));
            }
        }
        let reach = crate::map::reach(self.place);
        for (n, camera) in
            cameras_at(self.place, self.streams, self.now.and_then(|n| n.time)).filter(|_| self.layers.cameras)
        {
            let (Some(x), Some(y)) = (camera.x, camera.y) else { continue };
            let height = camera.height.unwrap_or(4.0) as f32;
            let color = camera_color(n);
            let (looks, half) =
                (camera.looks_deg.unwrap_or(0.0).to_radians(), (camera.fov_deg.unwrap_or(60.0) / 2.0).to_radians());
            let ground: Vec<V3> = std::iter::once(at([x, y], 0.03))
                .chain((0..17).map(|i| {
                    let a = looks - half + f64::from(i) * half / 8.0;
                    at([x + reach * a.cos(), y + reach * a.sin()], 0.03)
                }))
                .collect();
            let fan: Vec<Pos2> = ground.iter().filter_map(|p| project(*p)).collect();
            if fan.len() == ground.len() {
                let mut mesh = Mesh::default();
                fan.iter().for_each(|p| mesh.colored_vertex(*p, color.gamma_multiply(0.14)));
                (1..fan.len() - 1).for_each(|i| mesh.add_triangle(0, i as u32, i as u32 + 1));
                painter.add(Shape::mesh(mesh));
            }
            line(&[at([x, y], 0.0), at([x, y], height)], Stroke::new(2.5, color));
            if let Some(top) = project(at([x, y], height)) {
                painter.circle_filled(top, 5.0, color);
                let name = self
                    .streams
                    .iter()
                    .find(|s| s.id == camera.stream)
                    .and_then(|s| s.name.as_deref())
                    .unwrap_or(&camera.stream);
                names.push((top, name, color));
            }
        }
        for trail in self.trails.iter().filter(|t| self.layers.trails && t.points.len() >= 2) {
            let color = Chosen::find(self.chosen, Some(&trail.visit)).map_or(DIM, |c| c.color);
            line(&trail.points.iter().map(|p| at(*p, 0.06)).collect::<Vec<_>>(), Stroke::new(3.0, color));
        }
        // the names lie on the ground, under what stands on them
        for zone in self.place.zones.iter().filter(|z| self.layers.zones && self.layers.labels && z.polygon.len() >= 3)
        {
            let n = zone.polygon.len() as f64;
            let middle = zone.polygon.iter().fold([0.0; 2], |s, p| [s[0] + p[0] / n, s[1] + p[1] / n]);
            if let Some(p) = project(at(middle, 0.05)) {
                let name = zone.name.as_deref().unwrap_or(&zone.id);
                names.push((p, name, PALE));
            }
        }
        let mut faces = Vec::new();
        let mut labels = Vec::new();
        for placed in placed(self.now, crate::map::in_metres(self.place)).into_iter().filter(|_| self.layers.objects) {
            let object = placed.object;
            let key = object.visit.as_deref().unwrap_or(&object.id);
            let chosen = Chosen::find(self.chosen, Some(key));
            let lit = Some(key) == self.highlight;
            let person = object.kind.as_deref() == Some("person");
            let color = chosen.map_or(if person { PERSON } else { VEHICLE }, |c| c.color);
            let edge =
                if lit { Stroke::new(2.0, Color32::WHITE) } else { Stroke::new(1.0, Color32::from_black_alpha(90)) };
            let relative_size = (!crate::map::in_metres(self.place)).then(|| (area.max[0] - area.min[0]) / 60.0);
            let (corners, height) = solid(&placed, relative_size);
            let ground: Vec<V3> = corners.iter().map(|c| at(*c, 0.0)).collect();
            faces.extend(box_faces(&ground, height, &orbit, rect, color, edge).into_iter().map(|face| (face, key)));
            // Mark the front of a headed vehicle. An unknown heading is an unmarked eight-sided block.
            if ground.len() == 4 && placed.outline.is_some() && object.heading_deg.is_some() {
                let front = scale(add(ground[0], ground[1]), 0.5);
                let back = scale(add(ground[2], ground[3]), 0.5);
                let arrow = add(front, scale(sub(back, front), 0.15));
                let side = scale(sub(ground[0], ground[1]), 0.32);
                let above = [0.0, 0.0, height + 0.03];
                // The footprint begins at front-left and front-right. Tip, rear-left, rear-right face upward.
                let vertices = [add(front, above), add(add(arrow, side), above), add(sub(arrow, side), above)];
                if let Some(marker) = face(&vertices, &orbit, rect, Color32::WHITE, Stroke::NONE) {
                    faces.push((marker, key));
                }
            }
            if let Some(c) = chosen {
                labels.extend(project(at(placed.at, height + 0.6)).map(|p| (p, c)));
            }
        }
        faces.sort_by(|a, b| b.0.depth.total_cmp(&a.0.depth));
        let mut hovered = None;
        for (face, visit) in faces {
            if let (Some(p), Shape::Path(path)) = (pointer, &face.shape)
                && egui::emath::Rect::from_points(&path.points).contains(p)
                && crate::map::polygon_contains(&path.points, p)
            {
                hovered = Some(visit.to_owned());
            }
            painter.add(face.shape);
        }
        if self.layers.labels {
            let mut occupied = Vec::new();
            for (p, c) in labels {
                crate::look::place_label(painter, rect, &mut occupied, p, &c.label, c.color, 12.5);
            }
            for (p, name, color) in names {
                crate::look::place_label(painter, rect, &mut occupied, p, name, color, 11.0);
            }
        }
        hovered
    }
}

/// The corners of what is drawn of an object on the ground (clockwise from above), and its height: a vehicle's shape
/// where it is drawn, or a slim box for a person (and for everything in a place whose coordinates are not metres).
fn solid(placed: &Placed, relative_size: Option<f64>) -> (Vec<[f64; 2]>, f32) {
    match &placed.outline {
        Some(outline) => (outline.clone(), size_of(placed.object)[2] as f32),
        None => {
            let ([x, y], r) = (placed.at, relative_size.unwrap_or(f64::from(PERSON_SIZE[0])) / 2.0);
            let height = relative_size.map_or(PERSON_SIZE[1], |size| size as f32);
            (vec![[x + r, y + r], [x + r, y - r], [x - r, y - r], [x - r, y + r]], height)
        }
    }
}

/// A point of the place on screen: its projection, if visible.
pub fn screen_point(orbit: &Orbit, p: V3, rect: Rect) -> Option<Pos2> {
    orbit.project(p, rect).map(|(p, _)| p)
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{pos2, vec2};

    #[test]
    fn the_orbit_projects_turns_and_zooms() {
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 300.0));
        let mut orbit = Orbit::top([0.0, 0.0, 0.0], 2.0);
        let (centre, depth) = orbit.project([0.0, 0.0, 0.0], rect).unwrap();
        assert!((centre - rect.center()).length() < 1e-3 && (depth - 2.0).abs() < 1e-3);
        assert!(orbit.project([0.0, 0.0, 5.0], rect).is_none(), "behind the eye");
        orbit.orbit(vec2(10.0, 1000.0));
        assert_eq!(orbit.pitch, 1.55);
        orbit.orbit(vec2(0.0, -1000.0));
        assert_eq!(orbit.pitch, 0.05, "never under the ground");
        orbit.distance = 60.0;
        orbit.zoom(100.0);
        assert!(orbit.distance < 60.0);
        orbit.zoom(1.0e6);
        assert_eq!(orbit.distance, 2.0, "never nearer than 2 m");
        orbit.zoom(-1.0e6);
        assert_eq!(orbit.distance, 5000.0);
        assert_eq!(normalize([0.0; 3]), [0.0; 3]);
        assert!(screen_point(&orbit, [0.0, 0.0, 0.0], rect).is_some());
    }

    #[test]
    fn a_box_seen_from_above_shows_its_top() {
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 300.0));
        let corners = [[2.0, 1.0, 0.0], [2.0, -1.0, 0.0], [-2.0, -1.0, 0.0], [-2.0, 1.0, 0.0]];
        let faces = box_faces(&corners, 2.0, &Orbit::top([0.0; 3], 20.0), rect, Color32::WHITE, Stroke::NONE);
        let nearest = faces.iter().map(|f| f.depth).fold(f32::INFINITY, f32::min);
        assert!((nearest - 18.0).abs() < 0.1, "the top, 2 m nearer than the ground: {nearest}");
        let below = Orbit { pitch: -0.5, ..Orbit::top([0.0; 3], 20.0) };
        let depths: Vec<f32> =
            box_faces(&corners, 2.0, &below, rect, Color32::WHITE, Stroke::NONE).iter().map(|f| f.depth).collect();
        // from below: the bottom (20 m away) and the near side; the top (21 m away) is behind them
        assert!(depths.len() == 2 && depths.iter().all(|d| *d < 20.5), "{depths:?}");
    }

    #[test]
    fn an_octagon_block_seen_from_above_and_from_the_side() {
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 300.0));
        let r = 1.0 / std::f32::consts::FRAC_PI_8.cos();
        let corners: Vec<V3> = (0..8)
            .map(|k| std::f32::consts::FRAC_PI_8 * (1.0 - 2.0 * k as f32))
            .map(|a| [r * a.cos(), r * a.sin(), 0.0])
            .collect();
        // from above: its top, 1.5 m nearer than the ground
        let top = box_faces(&corners, 1.5, &Orbit::top([0.0; 3], 20.0), rect, Color32::WHITE, Stroke::NONE);
        let nearest = top.iter().map(|f| f.depth).fold(f32::INFINITY, f32::min);
        assert!((nearest - 18.5).abs() < 0.1, "{nearest}");
        // from the side: the top and the sides that face the eye, at most half of the eight
        let side = box_faces(&corners, 1.5, &Orbit::default(), rect, Color32::WHITE, Stroke::NONE);
        assert!((3..=5).contains(&side.len()), "{}", side.len());
    }

    #[test]
    fn slivers_are_dropped_and_sharp_corners_cut() {
        let square = [pos2(0.0, 0.0), pos2(10.0, 0.0), pos2(10.0, 10.0), pos2(0.0, 10.0)];
        assert_eq!(blunt(&square).unwrap(), square);
        assert!(blunt(&[pos2(0.0, 0.0), pos2(100.0, 0.0), pos2(100.0, 0.2), pos2(0.0, 0.2)]).is_none());
        let sliver = [pos2(0.0, 0.0), pos2(50.0, -0.5), pos2(100.0, 0.0), pos2(50.0, 1.0)];
        let cut = blunt(&sliver).unwrap();
        assert_eq!(cut.len(), 6);
        for i in 0..6 {
            let (a, b) = (cut[(i + 5) % 6] - cut[i], cut[(i + 1) % 6] - cut[i]);
            assert!(a.dot(b) <= 1e-3 * a.length() * b.length(), "corner {i} of {cut:?}");
        }
    }

    #[test]
    fn no_outline_of_under_three_corners_one_spot_or_no_numbers() {
        assert!(blunt(&[]).is_none() && blunt(&[pos2(0.0, 0.0), pos2(10.0, 0.0)]).is_none());
        assert!(blunt(&[pos2(5.0, 5.0); 4]).is_none());
        assert!(blunt(&[pos2(0.0, 0.0), pos2(10.0, 0.0), pos2(f32::NAN, 10.0)]).is_none());
        assert!(blunt(&[pos2(0.0, 0.0), pos2(10.0, 0.0), pos2(10.0, f32::INFINITY)]).is_none());
    }

    #[test]
    fn a_place_far_from_the_origin_and_an_empty_rect_are_painted() {
        // far from the origin a step of 2 is lost in rounding (x + 2 == x): the grid ends all the same
        let zone = serde_json::json!({"id": "z", "polygon": [[1e17, 0.0], [1e17 + 16.0, 0.0], [1e17 + 16.0, 10.0]]});
        let place = Place::from_value(&serde_json::json!({"id": "far", "zones": [zone]})).unwrap();
        let mut orbit = Orbit::framing(&place, None);
        let ctx = egui::Context::default();
        ctx.run_ui(Default::default(), |ui| {
            let (rect, view) =
                (Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 300.0)), SceneView::new(&place, None, &mut orbit));
            view.paint(&ui.painter_at(rect), rect);
            view.paint(&ui.painter_at(Rect::NOTHING), Rect::NOTHING);
        })
        .drop_without_applying_deltas();
    }
}
