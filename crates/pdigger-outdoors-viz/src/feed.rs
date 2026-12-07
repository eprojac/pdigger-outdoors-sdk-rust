//! [`EventFeed`]: what happened, newest first: visits coming and leaving, and the rest of the unit's events.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};

use egui::{Color32, Rect, RichText, Sense, Stroke, Ui, vec2};
use pdigger_outdoors_sdk::{DateTime, Event, Message, VisitReport};

use crate::craft::{IconButton, IconButtonStyle, Tokens};
use crate::look::{Chosen, event_color};

/// The kinds of event that are a coming or a going.
const COMINGS: [&str; 4] = ["arrived", "left", "opened", "closed"];

/// Feeds made so far: each scrolls on its own, also beside another in one `Ui`.
static FEEDS: AtomicU64 = AtomicU64::new(0);

/// One line of the feed.
#[derive(Debug, Clone, PartialEq)]
pub struct FeedLine {
    /// When.
    pub time: DateTime,
    /// What is shown: the SDK's words, without the day (`05:31:20Z weighbridge-V000017 arrived`).
    pub text: String,
    /// The visit it is about.
    pub visit: Option<String>,
    /// The kind of event (`arrived`, `stopped`, ...), or of a visit message's change (`opened`, `closed`, ...).
    pub kind: String,
}

impl FeedLine {
    /// The line of an event: its sentence ([`Event::describe`]) with the time of day in front.
    pub fn event(event: &Event) -> FeedLine {
        let said = event.describe();
        let text = said.split_once(' ').map_or(said.clone(), |(_, rest)| rest.to_owned());
        FeedLine { time: event.time, text, visit: event.visit.clone(), kind: event.kind.clone() }
    }

    /// The line of a live message ([`OutdoorsClient::live`](pdigger_outdoors_sdk::OutdoorsClient::live)) that tells of a
    /// visit or an event; `None` for the others (a place's `now`, a camera, the alignment, the connection).
    pub fn message(message: &Message) -> Option<FeedLine> {
        match message {
            Message::Event(m) => Some(FeedLine::event(&m.event)),
            Message::Visit(m) => {
                let time = m.time.or(m.visit.end).unwrap_or(m.visit.start);
                let kind = m.change.clone().unwrap_or_else(|| m.visit.state.clone());
                let text = format!("{} {}", clock(time), message.describe());
                Some(FeedLine { time, text, visit: Some(m.visit.id.clone()), kind })
            }
            _ => None,
        }
    }

    /// The line of a visit that ended ([`Yard::follow`](pdigger_outdoors_sdk::Yard::follow)): the first line of its
    /// report.
    pub fn report(report: &VisitReport) -> FeedLine {
        let time = report.end().unwrap_or(report.start());
        let first = report.describe().lines().next().unwrap_or_default().to_owned();
        FeedLine {
            time,
            text: format!("{} {first}", clock(time)),
            visit: Some(report.id().to_owned()),
            kind: "closed".into(),
        }
    }

    /// Whether it tells of a visit coming or leaving.
    pub fn is_coming_or_going(&self) -> bool {
        COMINGS.contains(&self.kind.as_str())
    }
}

/// `05:31:20Z`, the time of day as the SDK writes it.
fn clock(time: DateTime) -> String {
    pdigger_outdoors_sdk::text::clock(time, time)
}

/// What happened, as a scrolling list, newest first, each line with a chip in the colour of its kind (or of its visit,
/// when that is chosen). Two toggles choose the comings and goings, the other events, or both. Hovering a line names its
/// visit (to highlight it in the other views).
///
/// ```
/// let mut feed = pdigger_outdoors_viz::EventFeed::new(100);
/// assert!(feed.is_empty());
/// # let ctx = egui::Context::default();
/// # ctx.run_ui(Default::default(), |ui| { feed.show(ui, &[]); }).drop_without_applying_deltas();
/// ```
#[derive(Debug)]
pub struct EventFeed {
    lines: VecDeque<FeedLine>,
    capacity: usize,
    number: u64,
    /// Show the comings and goings.
    pub show_comings: bool,
    /// Show the other events.
    pub show_others: bool,
}

impl Default for EventFeed {
    fn default() -> Self {
        EventFeed::new(500)
    }
}

impl Clone for EventFeed {
    /// The same lines, in a feed that scrolls on its own.
    fn clone(&self) -> Self {
        EventFeed { lines: self.lines.clone(), number: FEEDS.fetch_add(1, Ordering::Relaxed), ..*self }
    }
}

impl EventFeed {
    /// A feed keeping the newest `capacity` lines.
    pub fn new(capacity: usize) -> EventFeed {
        let number = FEEDS.fetch_add(1, Ordering::Relaxed);
        EventFeed { lines: VecDeque::new(), capacity: capacity.max(1), number, show_comings: true, show_others: true }
    }

    /// Adds a line (the oldest goes when it is full).
    pub fn push(&mut self, line: FeedLine) {
        if self.lines.len() == self.capacity {
            self.lines.pop_back();
        }
        self.lines.push_front(line);
    }

    /// Adds an event.
    pub fn push_event(&mut self, event: &Event) {
        self.push(FeedLine::event(event));
    }

    /// Adds a live message, when it tells of a visit or an event.
    pub fn push_message(&mut self, message: &Message) {
        if let Some(line) = FeedLine::message(message) {
            self.push(line);
        }
    }

    /// Empties the feed.
    pub fn clear(&mut self) {
        self.lines.clear();
    }

    /// The lines shown, newest first.
    pub fn lines(&self) -> impl Iterator<Item = &FeedLine> {
        self.lines.iter().filter(|l| if l.is_coming_or_going() { self.show_comings } else { self.show_others })
    }

    /// Lines kept (shown or not).
    pub fn len(&self) -> usize {
        self.lines.len()
    }

    /// No lines.
    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    /// Paints the toggles and the list; returns the visit of the line under the pointer. The lines of `chosen` visits
    /// have their colour.
    pub fn show(&mut self, ui: &mut Ui, chosen: &[Chosen]) -> Option<String> {
        let t = Tokens::get(ui.ctx());
        let style = IconButtonStyle::from_tokens(&t);
        ui.horizontal(|ui| {
            ui.label(crate::craft::theme::caption("What happened"));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let size = vec2(22.0, 22.0);
                if IconButton::new("Show the other events", size, &style)
                    .selected(self.show_others)
                    .show(ui, paint_bars)
                    .clicked()
                {
                    self.show_others = !self.show_others;
                }
                if IconButton::new("Show comings and goings", size, &style)
                    .selected(self.show_comings)
                    .show(ui, paint_dot)
                    .clicked()
                {
                    self.show_comings = !self.show_comings;
                }
            });
        });
        ui.separator();
        let mut hovered = None;
        let scroll = egui::ScrollArea::vertical().id_salt(("what-happened", self.number)).auto_shrink([false, false]);
        scroll.show(ui, |ui| {
            if self.lines().next().is_none() {
                ui.label(RichText::new("Nothing yet").color(t.text_dim));
            }
            for line in self.lines() {
                let color = Chosen::find(chosen, line.visit.as_deref()).map_or(event_color(&line.kind), |c| c.color);
                let row = ui.horizontal(|ui| {
                    let (chip, _) = ui.allocate_exact_size(vec2(4.0, 16.0), Sense::hover());
                    ui.painter().rect_filled(chip, 2.0, color);
                    let strong = line.is_coming_or_going();
                    let text = RichText::new(&line.text).color(if strong { t.text_strong } else { t.text });
                    ui.add(egui::Label::new(if strong { text } else { text.small() }).wrap());
                });
                if row.response.contains_pointer() {
                    hovered = line.visit.clone();
                }
            }
        });
        hovered
    }
}

/// The toggle of comings and goings: a dot.
fn paint_dot(ui: &Ui, rect: Rect, color: Color32) {
    ui.painter().circle_filled(rect.center(), 3.5, color);
}

/// The toggle of the other events: three bars.
fn paint_bars(ui: &Ui, rect: Rect, color: Color32) {
    for i in -1..=1 {
        let y = rect.center().y + i as f32 * 4.0;
        ui.painter()
            .line_segment([egui::pos2(rect.min.x + 6.0, y), egui::pos2(rect.max.x - 6.0, y)], Stroke::new(1.5, color));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn feeds_in_one_ui_scroll_on_their_own_copies_too() {
        let (mut one, mut two) = (EventFeed::new(1), EventFeed::new(2));
        let line = FeedLine { time: DateTime::from_ms(0), text: "arrived".into(), visit: None, kind: "arrived".into() };
        two.push(line.clone());
        two.show_others = false;
        let mut copy = two.clone();
        assert_eq!((copy.lines().collect::<Vec<_>>(), copy.capacity, copy.show_others), (vec![&line], 2, false));
        let ctx = egui::Context::default();
        let mut ids = Vec::new();
        ctx.run_ui(Default::default(), |ui| {
            for feed in [&mut one, &mut two, &mut copy] {
                feed.show(ui, &[]);
            }
            let salts = [&one, &two, &copy].map(|feed| egui::IdSalt::new(("what-happened", feed.number)));
            ids = salts.map(|salt| ui.make_persistent_id(salt)).to_vec();
        })
        .drop_without_applying_deltas();
        assert!(ids[0] != ids[1] && ids[1] != ids[2] && ids[0] != ids[2], "{ids:?}");
        assert!(ids.iter().all(|id| egui::scroll_area::State::load(&ctx, *id).is_some()));
    }
}
