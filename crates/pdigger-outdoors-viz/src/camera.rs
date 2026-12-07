//! [`CameraView`]: one camera's picture with the boxes of what the unit found in it.

use egui::{
    Align2, Color32, FontId, Painter, Pos2, Rect, Response, Sense, Stroke, StrokeKind, TextureId, Ui, pos2, vec2,
};
use pdigger_outdoors_sdk::{Frame, Now};

use crate::craft::Tokens;
use crate::look::{BOX, Chosen, DIM, PALE, chip, chip_size};

/// One box to draw over a camera's picture.
#[derive(Debug, Clone, PartialEq)]
pub struct CameraBox {
    /// What the stream calls the object (its track), such as `v12`.
    pub track: String,
    /// The visit it belongs to (the place's object has the visit's id).
    pub visit: Option<String>,
    /// `vehicle` or `person`.
    pub kind: Option<String>,
    /// The model's word for it, such as `Semi + trailer(s)`.
    pub label: Option<String>,
    /// Left, top, right, bottom, as shares of the picture (0 to 1).
    pub area: [f64; 4],
}

impl CameraBox {
    /// The boxes of a stream's frame: every object that has a box.
    pub fn of_frame(frame: &Frame) -> Vec<CameraBox> {
        let boxed = frame.objects.iter().filter_map(|o| Some((o, o.box_?)));
        boxed
            .map(|(o, area)| CameraBox {
                track: o.id.clone(),
                visit: o.object.clone(),
                kind: o.kind.clone(),
                label: o.label.clone(),
                area,
            })
            .collect()
    }

    /// The boxes the place's objects have in one stream's picture (a `now` of the unit, or a recorded one).
    pub fn of_now(now: &Now, stream: &str) -> Vec<CameraBox> {
        let boxed = now.objects.iter().filter_map(|o| Some((o, *o.boxes.get(stream)?)));
        boxed
            .map(|(o, area)| CameraBox {
                track: o.tracks.get(stream).cloned().unwrap_or_else(|| o.id.clone()),
                visit: o.visit.clone().or(Some(o.id.clone())),
                kind: o.kind.clone(),
                label: o.label.clone(),
                area,
            })
            .collect()
    }
}

/// What [`CameraView::show`] gives back.
#[derive(Debug)]
pub struct CameraResponse {
    /// The area's response (hover, clicks).
    pub response: Response,
    /// The visit (or, without one, the track) of the box under the pointer.
    pub hovered: Option<String>,
}

/// A camera's picture, fitted into the space it is given, with a box for everything the unit found in it: thin for all,
/// bold in its colour for a chosen visit, with the visit's facts in a label beside it (as the deck's pictures do). Without
/// a picture (a recording has none) the boxes are drawn on the slate of the views. Hovering a box names it.
///
/// ```
/// # let ctx = egui::Context::default();
/// # ctx.run_ui(Default::default(), |ui| {
/// use pdigger_outdoors_viz::{CameraBox, CameraView};
///
/// let boxes = [CameraBox { track: "v12".into(), visit: None, kind: None, label: None, area: [0.1, 0.4, 0.5, 0.7] }];
/// let shown = CameraView::new(&boxes).title("Gatehouse").show(ui);
/// assert!(shown.hovered.is_none());
/// # }).drop_without_applying_deltas();
/// ```
#[derive(Clone, Copy)]
pub struct CameraView<'a> {
    boxes: &'a [CameraBox],
    picture: Option<(TextureId, [usize; 2])>,
    size: [usize; 2],
    chosen: &'a [Chosen],
    highlight: Option<&'a str>,
    title: Option<&'a str>,
}

impl<'a> CameraView<'a> {
    /// A view of these boxes.
    pub fn new(boxes: &'a [CameraBox]) -> Self {
        CameraView { boxes, picture: None, size: [1280, 720], chosen: &[], highlight: None, title: None }
    }

    /// The picture under the boxes: an egui texture (of [`picture::decode`](crate::picture::decode)) and its size in
    /// pixels.
    pub fn picture(mut self, texture: TextureId, size: [usize; 2]) -> Self {
        (self.picture, self.size) = (Some((texture, size)), size);
        self
    }

    /// The size of the camera's pictures in pixels, when there is no picture (1280 x 720 when not given).
    pub fn size(mut self, size: [usize; 2]) -> Self {
        self.size = size;
        self
    }

    /// Visits drawn bold, in their colours and with their labels.
    pub fn chosen(mut self, chosen: &'a [Chosen]) -> Self {
        self.chosen = chosen;
        self
    }

    /// A visit drawn bold in white (the one under the pointer elsewhere).
    pub fn highlight(mut self, visit: Option<&'a str>) -> Self {
        self.highlight = visit;
        self
    }

    /// The camera's name, written in its lower left corner.
    pub fn title(mut self, title: &'a str) -> Self {
        self.title = Some(title);
        self
    }

    /// Where the picture goes in `rect`: fitted, keeping its shape, in the middle.
    pub fn fit(&self, rect: Rect) -> Rect {
        let [w, h] = self.size.map(|v| v.max(1) as f32);
        let k = (rect.width() / w).min(rect.height() / h).max(0.0);
        Rect::from_center_size(rect.center(), vec2(w * k, h * k))
    }

    /// Takes the space left in `ui` and paints into it.
    pub fn show(self, ui: &mut Ui) -> CameraResponse {
        let (rect, response) = ui.allocate_exact_size(ui.available_size(), Sense::click());
        let hovered = self.paint(&ui.painter_at(rect), rect, response.hover_pos());
        CameraResponse { response, hovered }
    }

    /// Paints into `rect`; returns the visit (or track) of the box under `pointer`.
    pub fn paint(&self, painter: &Painter, rect: Rect, pointer: Option<Pos2>) -> Option<String> {
        let t = Tokens::get(painter.ctx());
        painter.rect_filled(rect, 0.0, t.viewport);
        let frame = self.fit(rect);
        match self.picture {
            Some((texture, _)) => {
                painter.image(texture, frame, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
            }
            None => {
                painter.rect_filled(frame, 0.0, t.viewport.gamma_multiply(1.18));
                painter.text(frame.center(), Align2::CENTER_CENTER, "no picture", FontId::proportional(12.0), DIM);
            }
        }
        let at = |b: &CameraBox| {
            let [x0, y0, x1, y1] = b.area.map(|v| v as f32);
            Rect::from_min_max(frame.lerp_inside(vec2(x0, y0)), frame.lerp_inside(vec2(x1, y1)))
        };
        let key = |b: &CameraBox| b.visit.clone().unwrap_or_else(|| b.track.clone());
        // the smallest box under the pointer: the one in front, most likely
        let hovered = pointer.and_then(|p| {
            let under = self.boxes.iter().filter(|b| at(b).contains(p));
            under.min_by(|a, b| at(a).area().total_cmp(&at(b).area())).map(key)
        });
        let marked = |b: &CameraBox| {
            let visit = b.visit.as_deref();
            let lit = hovered.as_deref() == Some(key(b).as_str()) || (visit.is_some() && visit == self.highlight);
            (Chosen::find(self.chosen, visit), lit)
        };
        let scale = (frame.width() / 960.0).clamp(0.8, 1.6);
        for b in self.boxes.iter().filter(|b| marked(b) == (None, false)) {
            painter.rect_stroke(at(b), 0.0, Stroke::new(1.5 * scale, BOX), StrokeKind::Middle);
        }
        let mut placed: Vec<Rect> = Vec::new();
        for b in self.boxes.iter().filter(|b| marked(b) != (None, false)) {
            let (chosen, lit) = marked(b);
            let color = chosen.map_or(Color32::WHITE, |c| c.color);
            let r = at(b);
            painter.rect_stroke(r, 0.0, Stroke::new(5.5 * scale, Color32::from_black_alpha(120)), StrokeKind::Middle);
            painter.rect_stroke(
                r,
                0.0,
                Stroke::new(3.0 * scale, if lit { Color32::WHITE } else { color }),
                StrokeKind::Middle,
            );
            let text = match chosen {
                Some(c) => c.label.clone(),
                None => format!("{} {}", b.label.as_deref().unwrap_or("object"), key(b)),
            };
            let size = 13.0 * scale;
            let wide = chip_size(painter, &text, size);
            let x = r.min.x.clamp(frame.min.x + 4.0, (frame.max.x - wide.x - 4.0).max(frame.min.x + 4.0));
            // above the box, under it, inside at its top: the first place that covers no label drawn before
            let tries = [r.min.y - wide.y - 3.0, r.max.y + 3.0, r.min.y + 4.0];
            let free = |y: &&f32| {
                let spot = Rect::from_min_size(pos2(x, **y), wide);
                frame.contains_rect(spot) && !placed.iter().any(|p| p.intersects(spot))
            };
            let y = tries.iter().find(free).copied().unwrap_or(tries[2]);
            placed.push(chip(
                painter,
                pos2(x, y),
                Align2::LEFT_TOP,
                &text,
                size,
                if lit { Color32::WHITE } else { color },
            ));
        }
        if let Some(title) = self.title {
            chip(painter, frame.left_bottom() + vec2(10.0, -10.0), Align2::LEFT_BOTTOM, title, 13.0, PALE);
        }
        hovered
    }
}
