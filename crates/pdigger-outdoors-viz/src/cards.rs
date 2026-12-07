//! [`VisitCard`]: a visit's report as a card.

use egui::{Color32, RichText, Sense, Ui, vec2};
use pdigger_outdoors_sdk::VisitReport;

use crate::craft::Tokens;
use crate::craft::theme::card;
use crate::look::facts;

/// A visit's report ([`VisitReport`], simple mode) as a Craft card: a chip of its colour and its facts in one line
/// ([`facts`]), the first line of the report (what it is, when, and whether it is complete) in strong letters, then the
/// report's other lines: looks, load, stops, passes, crossings, cameras, and what is not sure.
///
/// ```
/// # let ctx = egui::Context::default();
/// # ctx.run_ui(Default::default(), |ui| {
/// use pdigger_outdoors_sdk::{Names, Visit, VisitReport};
///
/// let visit = Visit::from_value(&serde_json::json!({
///     "id": "weighbridge-V000017", "state": "open", "start": "2026-12-03T05:31:20Z", "type": "car",
/// }))
/// .unwrap();
/// let report = VisitReport::new(visit, Names::default());
/// let card = pdigger_outdoors_viz::VisitCard::new(&report, pdigger_outdoors_viz::look::PALETTE[0]);
/// assert_eq!(card.lines()[0], "car weighbridge-V000017, since 2026-12-03 05:31:20Z, still here");
/// card.show(ui);
/// # }).drop_without_applying_deltas();
/// ```
#[derive(Clone, Copy)]
pub struct VisitCard<'a> {
    report: &'a VisitReport,
    color: Color32,
}

impl<'a> VisitCard<'a> {
    /// The card of `report`, with a chip of `color`.
    pub fn new(report: &'a VisitReport, color: Color32) -> Self {
        VisitCard { report, color }
    }

    /// The lines of the report ([`VisitReport::describe`]), without the blanks in front.
    pub fn lines(&self) -> Vec<String> {
        self.report.describe().lines().map(|l| l.trim_start().to_owned()).collect()
    }

    /// Paints the card, as wide as `ui` is.
    pub fn show(self, ui: &mut Ui) {
        let t = Tokens::get(ui.ctx());
        card(ui, &t, egui::Margin::same(2), egui::Margin::same(8), |ui| {
            ui.horizontal(|ui| {
                let (chip, _) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
                ui.painter().circle_filled(chip.center(), 5.0, self.color);
                ui.label(crate::craft::theme::caption(&facts(&self.report.visit)));
            });
            let lines = self.lines();
            ui.add(egui::Label::new(RichText::new(&lines[0]).color(t.text_strong)).wrap());
            for line in &lines[1..] {
                ui.add(egui::Label::new(RichText::new(line).color(t.text).small()).wrap());
            }
        });
    }
}
