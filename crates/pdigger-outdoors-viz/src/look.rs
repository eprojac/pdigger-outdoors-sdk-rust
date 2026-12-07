//! How the views draw a yard: the colours of chosen visits and of cameras, the labels on dark plates, and a visit's facts
//! in one short line. The same look as the pictures of the SDK's deck, on the slate of the Craft views.

use egui::{Align2, Color32, CornerRadius, FontId, Painter, Pos2, Rect, vec2};
use pdigger_outdoors_sdk::text::{cargo_words, load_words, noun, trailer_load_words};
use pdigger_outdoors_sdk::{Load, Visit, YardObject};

/// The colours of chosen visits, and of cameras, in their order: blue, orange, teal, purple, yellow, red.
pub const PALETTE: [Color32; 6] = [
    Color32::from_rgb(63, 169, 222),
    Color32::from_rgb(240, 148, 82),
    Color32::from_rgb(38, 178, 146),
    Color32::from_rgb(150, 112, 222),
    Color32::from_rgb(233, 196, 106),
    Color32::from_rgb(226, 86, 66),
];

/// A vehicle that is not chosen.
pub const VEHICLE: Color32 = Color32::from_rgb(120, 130, 128);
/// A person who is not chosen.
pub const PERSON: Color32 = Color32::from_rgb(200, 205, 200);
/// The face of a zone.
pub const ZONE: Color32 = Color32::from_rgb(58, 69, 68);
/// The edge of a zone.
pub const ZONE_EDGE: Color32 = Color32::from_rgb(128, 140, 136);
/// A gate, the line that is crossed.
pub const GATE: Color32 = Color32::from_rgb(233, 196, 106);
/// The thin box of everything a camera sees.
pub const BOX: Color32 = Color32::from_rgba_unmultiplied_const(235, 238, 232, 150);
/// Light lettering.
pub const PALE: Color32 = Color32::from_rgb(220, 225, 220);
/// Quiet lettering: scale bars, notes.
pub const DIM: Color32 = Color32::from_rgb(138, 147, 143);
/// The plate under a label.
pub const PLATE: Color32 = Color32::from_rgb(11, 15, 16);

/// The colour of the `n`-th chosen visit or camera.
pub fn color_of(n: usize) -> Color32 {
    PALETTE[n % PALETTE.len()]
}

/// The colour of an event's kind in the feed: what came teal, what left orange, the rest quiet.
pub fn event_color(kind: &str) -> Color32 {
    match kind {
        "arrived" | "opened" => PALETTE[2],
        "left" | "closed" => PALETTE[1],
        "stopped" | "moving" | "entered" | "exited" | "crossed" => PALETTE[0],
        _ => DIM,
    }
}

/// A visit picked out in the views: drawn in its colour, with its line of facts.
#[derive(Debug, Clone, PartialEq)]
pub struct Chosen {
    /// The visit's id (on the map and in a camera's picture, the id of its object).
    pub visit: String,
    /// Its colour.
    pub color: Color32,
    /// What is written beside it, such as `semi-trailer · 2 trailers · 25-50 % full`.
    pub label: String,
}

impl Chosen {
    /// A visit picked out in the `n`-th colour of [`PALETTE`], with its [`facts`].
    pub fn new(visit: &Visit, n: usize) -> Chosen {
        Chosen { visit: visit.id.clone(), color: color_of(n), label: facts(visit) }
    }

    /// The one of `chosen` that is about `visit`.
    pub fn find<'a>(chosen: &'a [Chosen], visit: Option<&str>) -> Option<&'a Chosen> {
        chosen.iter().find(|c| Some(c.visit.as_str()) == visit)
    }
}

/// A visit in one short line, from its own fields: what it is, and what the unit read of it. A vehicle:
/// `semi-trailer · 2 trailers · 25-50 % full · about 12 block trays`; a person: `person · hard hat · no hi-vis vest`.
/// When the unit tells each trailer's load, that is the load: `semi-trailer · 2 trailers · front 50-75 % full, rear not
/// visible` ([`trailer_facts`]). The words are the SDK's ([`noun`], [`load_words`], [`cargo_words`]).
pub fn facts(visit: &Visit) -> String {
    let mut words = vec![noun(visit.type_.as_deref(), visit.kind.as_deref())];
    if let Some(person) = &visit.person {
        words.extend(person.hard_hat.map(|on| if on { "hard hat" } else { "no hard hat" }.to_owned()));
        words.extend(person.hi_vis.map(|on| if on { "hi-vis vest" } else { "no hi-vis vest" }.to_owned()));
    }
    words.extend(
        visit
            .trailers
            .filter(|n| *n > 0)
            .map(|n| if n == 1 { "1 trailer".to_owned() } else { format!("{n} trailers") }),
    );
    words.extend(load_of(visit.load.as_ref()));
    words.extend(cargo_words(visit.cargo.as_ref()));
    words.join(" · ")
}

/// An object of the place in one short line: what it is, its load (each trailer's, when the unit tells it) and its
/// cargo.
pub fn object_facts(object: &YardObject) -> String {
    let mut words = vec![noun(object.type_.as_deref(), object.kind.as_deref())];
    words.extend(load_of(object.load.as_ref()));
    words.extend(cargo_words(object.cargo.as_ref()));
    words.join(" · ")
}

/// The load in a line of facts: each trailer's ([`trailer_facts`]), else the whole load's.
fn load_of(load: Option<&Load>) -> Option<String> {
    trailer_facts(load).or_else(|| load_said(load_words(load)))
}

/// Each trailer's load, front first, when the unit tells it ([`Load::per_trailer`], of a rig of two trailers or more):
/// `front 50-75 % full, rear not visible`; `both 75-100 % full` (`all ...` of three or more) when they are alike. None
/// when the unit does not tell it, or tells nothing of any trailer.
pub fn trailer_facts(load: Option<&Load>) -> Option<String> {
    let rows = load.map_or(&[][..], |load| &load.per_trailer[..]);
    let said: Vec<Option<String>> = rows.iter().map(trailer_load_words).collect();
    if rows.len() < 2 || said.iter().all(Option::is_none) {
        return None;
    }
    let each: Vec<String> = said.into_iter().map(|w| w.unwrap_or_else(|| "not known".to_owned())).collect();
    if each.iter().all(|w| *w == each[0]) {
        return Some(format!("{} {}", if rows.len() == 2 { "both" } else { "all" }, each[0]));
    }
    Some(rows.iter().zip(&each).map(|(t, w)| format!("{} {w}", t.position)).collect::<Vec<_>>().join(", "))
}

/// Load words as a line of what is there says them: `load ` in front unless they begin with a digit or are `loaded` or
/// `empty` (SDK-DESIGN.md, 6.4).
fn load_said(words: Option<String>) -> Option<String> {
    words.map(|w| {
        if w.starts_with(|c: char| c.is_ascii_digit()) || w == "loaded" || w == "empty" {
            w
        } else {
            format!("load {w}")
        }
    })
}

/// A label: `text` in `color` on a dark plate with soft corners, placed by `align` at `at`. Returns the plate.
pub fn chip(painter: &Painter, at: Pos2, align: Align2, text: &str, size: f32, color: Color32) -> Rect {
    let galley = painter.layout_no_wrap(text.to_owned(), FontId::proportional(size), color);
    let pad = vec2(size * 0.45, size * 0.25);
    let plate = align.anchor_size(at, galley.size() + 2.0 * pad);
    painter.rect_filled(plate, CornerRadius::same((size * 0.35) as u8), PLATE.gamma_multiply(0.92));
    painter.galley(plate.min + pad, galley, color);
    plate
}

/// The size [`chip`] would take, without drawing it.
pub fn chip_size(painter: &Painter, text: &str, size: f32) -> egui::Vec2 {
    let galley = painter.layout_no_wrap(text.to_owned(), FontId::proportional(size), PALE);
    galley.size() + vec2(size * 0.9, size * 0.5)
}

/// Place a site label near its anchor, keeping it inside the view and clear of earlier labels.
pub(crate) fn place_label(
    painter: &Painter,
    view: Rect,
    taken: &mut Vec<Rect>,
    at: Pos2,
    text: &str,
    color: Color32,
    font: f32,
) {
    if !view.contains(at) {
        return;
    }
    let size = chip_size(painter, text, font);
    if size.x > view.width() || size.y > view.height() {
        return;
    }
    let gap = size.y + 3.0;
    for row in [0, -1, 1, -2, 2, -3, 3] {
        for dx in [7.0, -7.0 - size.x] {
            let desired = at + vec2(dx, -size.y / 2.0 + row as f32 * gap);
            let min = desired.clamp(view.min, view.max - size);
            let plate = Rect::from_min_size(min, size);
            if taken.iter().any(|r| r.expand(1.5).intersects(plate)) {
                continue;
            }
            painter.line_segment([at, plate.clamp(at)], egui::Stroke::new(1.0, color));
            chip(painter, min, Align2::LEFT_TOP, text, font, color);
            taken.push(plate);
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pdigger_outdoors_sdk::serde_json::json;

    #[test]
    fn labels_use_only_free_space_and_leave_outside_or_oversized_anchors_clear() {
        let ctx = egui::Context::default();
        ctx.run_ui(Default::default(), |ui| {
            let at = egui::pos2(50., 50.);
            let tiny = Rect::from_center_size(at, egui::vec2(2., 2.));
            let view = Rect::from_center_size(at, egui::vec2(190., 85.));
            let mut occupied = Vec::new();
            place_label(ui.painter(), tiny, &mut occupied, at, "Gatehouse", Color32::WHITE, 13.);
            place_label(
                ui.painter(),
                view,
                &mut occupied,
                view.max + egui::vec2(4., 1.),
                "Gatehouse",
                Color32::WHITE,
                13.,
            );
            assert!(occupied.is_empty());

            place_label(ui.painter(), view, &mut occupied, at, "Gatehouse", Color32::WHITE, 13.);
            assert_eq!(occupied.len(), 1);
            assert!(view.contains_rect(occupied[0]));
            occupied.push(view);
            place_label(ui.painter(), view, &mut occupied, at, "Barrier end", Color32::WHITE, 13.);
            assert_eq!(occupied.len(), 2);
        })
        .drop_without_applying_deltas();
    }

    #[test]
    fn colours_go_round() {
        assert_eq!(color_of(0), PALETTE[0]);
        assert_eq!(color_of(7), PALETTE[1]);
        let kinds = ["arrived", "left", "stopped", "load"].map(event_color);
        assert_eq!(kinds, [PALETTE[2], PALETTE[1], PALETTE[0], DIM]);
    }

    #[test]
    fn the_facts_of_visits_and_objects() {
        let truck = Visit::from_value(&json!({
            "id": "v", "state": "closed", "start": "2026-12-03T05:00:00Z", "kind": "vehicle", "type": "semi_trailer",
            "trailers": 2, "load": {"state": "loaded", "band": [25, 50]}, "cargo": {"kind": "block_trays", "count": 12},
        }))
        .unwrap();
        assert_eq!(facts(&truck), "semi-trailer · 2 trailers · 25-50 % full · about 12 block trays");
        let one = Visit::from_value(&json!({
            "id": "w", "state": "open", "start": "2026-12-03T05:00:00Z", "kind": "vehicle", "type": "straight_truck",
            "trailers": 1, "load": {"state": "hidden"},
        }))
        .unwrap();
        assert_eq!(facts(&one), "straight truck · 1 trailer · load not visible");
        let person = Visit::from_value(&json!({
            "id": "p", "state": "open", "start": "2026-12-03T05:00:00Z", "kind": "person", "type": "human",
            "person": {"hard_hat": true, "hi_vis": false}, "trailers": 0,
        }))
        .unwrap();
        assert_eq!(facts(&person), "person · hard hat · no hi-vis vest");
        let bare = Visit::from_value(&json!({
            "id": "b", "state": "open", "start": "2026-12-03T05:00:00Z", "person": {"hard_hat": false, "hi_vis": true},
            "load": {"state": "empty"},
        }))
        .unwrap();
        assert_eq!(facts(&bare), "object · no hard hat · hi-vis vest · empty");
        let object = YardObject::from_value(&json!({
            "id": "o", "kind": "vehicle", "type": "car", "load": {"state": "loaded"}, "cargo": {"kind": "bulk"},
        }))
        .unwrap();
        assert_eq!(object_facts(&object), "car · loaded · bulk load");
        let rig = |rows: pdigger_outdoors_sdk::serde_json::Value| {
            Visit::from_value(&json!({
                "id": "r", "state": "open", "start": "2026-12-03T05:00:00Z", "kind": "vehicle", "type": "semi_trailer",
                "trailers": 2, "load": {"state": "loaded", "band": [50, 75], "per_trailer": rows},
            }))
            .unwrap()
        };
        let front = json!({"position": "front", "state": "loaded", "band": [50, 75]});
        let rear = json!({"position": "rear", "state": "hidden"});
        assert_eq!(
            facts(&rig(json!([front, rear]))),
            "semi-trailer · 2 trailers · front 50-75 % full, rear not visible"
        );
        let alike = json!([front, {"position": "rear", "state": "loaded", "band": [50, 75]}]);
        assert_eq!(facts(&rig(alike)), "semi-trailer · 2 trailers · both 50-75 % full");
        let empty = json!({"position": "front", "state": "empty"});
        assert_eq!(trailer_facts(rig(json!([empty, empty, empty])).load.as_ref()).as_deref(), Some("all empty"));
        let unknown = json!([front, {"position": "rear"}]);
        assert_eq!(trailer_facts(rig(unknown).load.as_ref()).as_deref(), Some("front 50-75 % full, rear not known"));
        let none = json!([{"position": "front"}, {"position": "rear"}]);
        assert_eq!(facts(&rig(none)), "semi-trailer · 2 trailers · 50-75 % full");
        assert_eq!(facts(&rig(json!([front]))), "semi-trailer · 2 trailers · 50-75 % full");
        assert_eq!(trailer_facts(None), None);
        let pup = YardObject::from_value(&json!({
            "id": "o", "kind": "vehicle", "type": "semi_trailer", "load": {"per_trailer": [front, rear]},
        }))
        .unwrap();
        assert_eq!(object_facts(&pup), "semi-trailer · front 50-75 % full, rear not visible");
        let chosen = [Chosen::new(&truck, 0), Chosen::new(&one, 1)];
        assert_eq!(Chosen::find(&chosen, Some("w")).map(|c| c.color), Some(PALETTE[1]));
        assert!(Chosen::find(&chosen, None).is_none());
    }
}
