//! Simple mode's results: a report for every visit, lists of them, and a summary of many (SDK-DESIGN.md, 6).

use std::collections::BTreeMap;
use std::ops::Deref;
use std::sync::Arc;

use serde_json::{Value, json};

use crate::models::{Doubt, Event, GateCrossing, Place, Stop, Stream, Visit, ZoneStay};
use crate::text::{self, Names, round3};
use crate::times::DateTime;

/// What every result has.
pub trait Described {
    /// What an empty list of them says.
    const NOTHING: &'static str = "nothing";

    /// Plain English.
    fn describe(&self) -> String;

    /// Plain data.
    fn to_value(&self) -> Value;
}

impl Described for Event {
    fn describe(&self) -> String {
        Event::describe(self)
    }

    fn to_value(&self) -> Value {
        Event::to_value(self)
    }
}

impl Described for Place {
    fn describe(&self) -> String {
        Place::describe(self)
    }

    fn to_value(&self) -> Value {
        Place::to_value(self)
    }
}

impl Described for Stream {
    fn describe(&self) -> String {
        Stream::describe(self)
    }

    fn to_value(&self) -> Value {
        Stream::to_value(self)
    }
}

impl Described for VisitReport {
    const NOTHING: &'static str = "no visits";

    fn describe(&self) -> String {
        VisitReport::describe(self)
    }

    fn to_value(&self) -> Value {
        VisitReport::to_value(self)
    }
}

/// A list of results that describes itself. Use it like a slice, or loop over it.
#[derive(Debug, Clone, PartialEq)]
pub struct Results<T>(Vec<T>);

impl<T: Described> Results<T> {
    /// Every result's text, one after the other.
    pub fn describe(&self) -> String {
        let texts: Vec<String> = self.iter().map(T::describe).collect();
        if texts.is_empty() { T::NOTHING.to_owned() } else { texts.join("\n") }
    }

    /// `{"items": [...]}`.
    pub fn to_value(&self) -> Value {
        json!({"items": self.iter().map(T::to_value).collect::<Vec<_>>()})
    }
}

impl<T> Results<T> {
    /// The results as a plain list.
    pub fn into_vec(self) -> Vec<T> {
        self.0
    }
}

impl<T> Deref for Results<T> {
    type Target = [T];

    fn deref(&self) -> &[T] {
        &self.0
    }
}

impl<T> FromIterator<T> for Results<T> {
    fn from_iter<I: IntoIterator<Item = T>>(items: I) -> Self {
        Self(items.into_iter().collect())
    }
}

impl<T> IntoIterator for Results<T> {
    type Item = T;
    type IntoIter = std::vec::IntoIter<T>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter()
    }
}

impl<'a, T> IntoIterator for &'a Results<T> {
    type Item = &'a T;
    type IntoIter = std::slice::Iter<'a, T>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}

/// The reports of many visits.
pub type Visits = Results<VisitReport>;

impl Visits {
    /// All of them in a few lines.
    pub fn summary(&self) -> Summary {
        summarize(self)
    }
}

/// One visit in plain English, and as a flat row for a table ([`VisitReport::to_value`]). Everything the unit knows about
/// the visit is in `visit`.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct VisitReport {
    /// The visit.
    pub visit: Arc<Visit>,
    names: Arc<Names>,
}

impl PartialEq for VisitReport {
    fn eq(&self, other: &Self) -> bool {
        self.visit == other.visit
    }
}

impl VisitReport {
    /// The report of a visit, with what its zones and gates are called.
    pub fn new(visit: impl Into<Arc<Visit>>, names: impl Into<Arc<Names>>) -> Self {
        Self { visit: visit.into(), names: names.into() }
    }

    /// The visit's id, such as `weighbridge-V000017`.
    pub fn id(&self) -> &str {
        &self.visit.id
    }

    /// The place.
    pub fn place(&self) -> Option<&str> {
        self.visit.place.as_deref()
    }

    /// `vehicle` or `person`.
    pub fn kind(&self) -> Option<&str> {
        self.visit.kind.as_deref()
    }

    /// The type's code, such as `semi_trailer`; none when it is not known.
    pub fn type_(&self) -> Option<&str> {
        self.visit.type_.as_deref()
    }

    /// The type in words, such as `semi-trailer`; without a type, `vehicle` or `person`.
    pub fn noun(&self) -> String {
        text::noun(self.type_(), self.kind())
    }

    /// `open` (still here), `closed` or `merged`.
    pub fn state(&self) -> &str {
        &self.visit.state
    }

    /// Its beginning.
    pub fn start(&self) -> DateTime {
        self.visit.start
    }

    /// When it was last seen; none while it is still here.
    pub fn end(&self) -> Option<DateTime> {
        self.visit.end
    }

    /// How long it stayed, in seconds.
    pub fn duration_s(&self) -> Option<f64> {
        self.visit.duration_s
    }

    /// Closed, and nothing in doubt (notes do not count).
    pub fn complete(&self) -> bool {
        self.visit.complete
    }

    /// What is not sure about it.
    pub fn doubts(&self) -> &[Doubt] {
        &self.visit.doubts
    }

    /// Why it is not complete, in words.
    pub fn why(&self) -> Vec<String> {
        text::doubt_words(text::visit_doubts(&self.visit).0)
    }

    /// What else to know about it, in words, such as `only one camera saw it where two should`.
    pub fn notes(&self) -> Vec<String> {
        text::doubt_words(text::visit_doubts(&self.visit).1)
    }

    /// The load when it came, in words, such as `50-75 % full`; none when it is not known.
    pub fn load_came(&self) -> Option<String> {
        text::load_facts(&self.visit).came
    }

    /// The load when it left, in words.
    pub fn load_left(&self) -> Option<String> {
        text::load_facts(&self.visit).left
    }

    /// The load of the visit as a whole, in words.
    pub fn load(&self) -> Option<String> {
        text::load_facts(&self.visit).at_all
    }

    /// What happened to the load here: `loaded_here`, `unloaded_here`, `none`, or none (not known).
    pub fn load_change(&self) -> Option<&str> {
        self.visit.load_change.as_deref()
    }

    /// How sure the loads are, 0 to 1: the less sure of the two readings, else the only one's.
    pub fn load_sure(&self) -> Option<f64> {
        text::load_facts(&self.visit).sure
    }

    /// The cargo in words, such as `14 block trays`.
    pub fn cargo(&self) -> Option<String> {
        text::cargo_words(self.visit.cargo.as_ref())
    }

    /// Where and when it stood still.
    pub fn stops(&self) -> &[Stop] {
        &self.visit.stops
    }

    /// How long it stood still in all, in seconds.
    pub fn stopped_s(&self) -> f64 {
        round3(self.stops().iter().fold(0.0, |sum, s| sum + s.duration_s.unwrap_or(0.0)))
    }

    /// The stays in a zone in which it did not stop meanwhile.
    pub fn passes(&self) -> Vec<&ZoneStay> {
        text::passes(&self.visit)
    }

    /// The lines it crossed.
    pub fn gates(&self) -> &[GateCrossing] {
        &self.visit.gates
    }

    /// The streams that saw it.
    pub fn cameras(&self) -> Vec<&str> {
        text::visit_cameras(&self.visit)
    }

    /// `false` when its times are nominal: a recording's true start is not known.
    pub fn clock_verified(&self) -> bool {
        !self.cameras().into_iter().any(|camera| self.names.is_unverified(camera))
    }

    /// Plain English: a line for the visit, then one for each thing to know about it.
    pub fn describe(&self) -> String {
        text::describe_visit(&self.visit, &self.names)
    }

    /// A flat row: the keys are the same in every language (SDK-DESIGN.md, 6.2).
    pub fn to_value(&self) -> Value {
        let (v, load) = (&*self.visit, text::load_facts(&self.visit));
        let zone_name = |zone: &str| self.names.zone(self.place(), zone).to_owned();
        let stop = |s: &Stop| {
            json!({
                "start": iso(Some(s.start)), "end": iso(s.end), "duration_s": s.duration_s, "zone": s.zone,
                "zone_name": s.zone.as_deref().map(zone_name),
                "whole": s.zone.as_ref().and_then(|_| text::whole_vehicle(v, s)),
            })
        };
        let pass = |z: &ZoneStay| {
            json!({
                "start": iso(Some(z.start)), "end": iso(z.end), "duration_s": z.duration_s, "zone": z.zone,
                "zone_name": zone_name(&z.zone),
            })
        };
        let gate = |g: &GateCrossing| {
            json!({
                "gate": g.gate, "gate_name": g.gate.as_deref().map(|gate| self.names.gate(self.place(), gate)),
                "time": iso(Some(g.time)), "direction": g.direction,
            })
        };
        let (colors, person) = (v.colors.as_ref(), v.person.as_ref());
        let trays = v.cargo.as_ref().filter(|cargo| cargo.kind.as_deref() == Some("block_trays"));
        json!({
            "id": v.id, "place": v.place, "kind": v.kind, "type": v.type_, "noun": self.noun(), "state": v.state,
            "start": iso(Some(v.start)), "end": iso(v.end), "duration_s": v.duration_s, "complete": v.complete,
            "doubts": v.doubts.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(),
            "why": self.why(), "notes": self.notes(),
            "load_came": load.came, "load_left": load.left, "load": load.at_all,
            "load_change": v.load_change, "load_sure": load.sure,
            "cargo": self.cargo(), "trays": trays.and_then(|cargo| cargo.count),
            "cab": colors.and_then(|c| c.cab.as_deref()), "body": colors.and_then(|c| c.body.as_deref()),
            "trailers": v.trailers,
            "hi_vis": person.and_then(|p| p.hi_vis), "hard_hat": person.and_then(|p| p.hard_hat),
            "posture": person.and_then(|p| p.posture.as_deref()),
            "stops": v.stops.iter().map(stop).collect::<Vec<_>>(), "stopped_s": self.stopped_s(),
            "passes": self.passes().into_iter().map(pass).collect::<Vec<_>>(),
            "gates": v.gates.iter().map(gate).collect::<Vec<_>>(),
            "cameras": self.cameras(), "clock_verified": self.clock_verified(), "text": self.describe(),
        })
    }
}

/// Many visits in a few lines (visits merged into others do not count).
#[derive(Debug, Clone, Default, PartialEq)]
#[non_exhaustive]
pub struct Summary {
    /// How many visits.
    pub visits: i64,
    /// Of vehicles.
    pub vehicles: i64,
    /// Of people.
    pub people: i64,
    /// Still here.
    pub open: i64,
    /// Finished.
    pub closed: i64,
    /// Finished, and nothing in doubt (notes do not count).
    pub complete: i64,
    /// Finished, and something in doubt.
    pub not_complete: i64,
    /// The earliest start.
    pub first: Option<DateTime>,
    /// The latest time anything was there.
    pub last: Option<DateTime>,
    /// The vehicles by type (`unknown` when it is not known).
    pub types: BTreeMap<String, i64>,
    /// The visits with a load to ask for, by its state: `loaded`, `empty`, `covered`, `hidden`, or `unknown`.
    pub loads: BTreeMap<String, i64>,
    /// Those of them that are closed, by what happened to the load here: `loaded_here`, `unloaded_here`, `none` (it did
    /// not change), or `unknown`.
    pub load_changes: BTreeMap<String, i64>,
    /// The average stay, in seconds.
    pub mean_s: Option<f64>,
    /// The longest stay, in seconds.
    pub longest_s: Option<f64>,
    /// Whose that was.
    pub longest_id: Option<String>,
    /// How many stops.
    pub stops: i64,
    /// How long they were in all, in seconds.
    pub stopped_s: f64,
    /// The stops on a zone, by the zone's name.
    pub stop_zones: BTreeMap<String, i64>,
    /// The visits every stream saw.
    pub cameras: BTreeMap<String, i64>,
    /// The visits of every place.
    pub places: BTreeMap<String, i64>,
    /// Why closed visits are not complete, by code.
    pub doubts: BTreeMap<String, i64>,
}

impl Summary {
    /// A few lines of plain English.
    pub fn describe(&self) -> String {
        text::describe_summary(self)
    }

    /// The same as data (SDK-DESIGN.md, 6.5).
    pub fn to_value(&self) -> Value {
        json!({
            "visits": self.visits, "vehicles": self.vehicles, "people": self.people,
            "open": self.open, "closed": self.closed, "complete": self.complete, "not_complete": self.not_complete,
            "first": iso(self.first), "last": iso(self.last),
            "types": self.types, "loads": self.loads, "load_changes": self.load_changes,
            "mean_s": self.mean_s, "longest_s": self.longest_s, "longest_id": self.longest_id,
            "stops": self.stops, "stopped_s": self.stopped_s, "stop_zones": self.stop_zones,
            "cameras": self.cameras, "places": self.places, "doubts": self.doubts,
        })
    }
}

/// The summary of these visits, in their order.
pub fn summarize<'a>(reports: impl IntoIterator<Item = &'a VisitReport>) -> Summary {
    let mut s = Summary::default();
    let (mut total, mut stays, mut stopped) = (0.0, 0_u32, 0.0);
    for r in reports.into_iter().filter(|r| r.state() != "merged") {
        let closed = r.state() == "closed";
        s.visits += 1;
        s.vehicles += i64::from(r.kind() == Some("vehicle"));
        s.people += i64::from(r.kind() == Some("person"));
        s.open += i64::from(r.state() == "open");
        s.closed += i64::from(closed);
        s.complete += i64::from(closed && r.complete());
        s.not_complete += i64::from(closed && !r.complete());
        s.first = Some(s.first.map_or(r.start(), |first| first.min(r.start())));
        s.last = s.last.max(Some(r.end().unwrap_or(r.start())));
        if r.kind() == Some("vehicle") {
            add(&mut s.types, text::said(&r.visit.type_).unwrap_or("unknown"));
        }
        if text::has_load(&r.visit) {
            add(&mut s.loads, text::load_state(&r.visit).unwrap_or("unknown"));
            if closed {
                let change = r.load_change().filter(|c| matches!(*c, "loaded_here" | "unloaded_here" | "none"));
                add(&mut s.load_changes, change.unwrap_or("unknown"));
            }
        }
        for stop in r.stops() {
            s.stops += 1;
            stopped += stop.duration_s.unwrap_or(0.0);
            if let Some(zone) = text::said(&stop.zone) {
                add(&mut s.stop_zones, r.names.zone(r.place(), zone));
            }
        }
        for camera in r.cameras() {
            add(&mut s.cameras, camera);
        }
        if let Some(place) = r.place() {
            add(&mut s.places, place);
        }
        if closed && !r.complete() {
            let mut codes: Vec<&str> = Vec::new();
            for doubt in text::visit_doubts(&r.visit).0 {
                if !codes.contains(&doubt.code.as_str()) {
                    codes.push(&doubt.code);
                    add(&mut s.doubts, &doubt.code);
                }
            }
        }
        if let Some(seconds) = r.duration_s().filter(|_| closed) {
            total += seconds;
            stays += 1;
            if s.longest_s.is_none_or(|longest| seconds > longest) {
                (s.longest_s, s.longest_id) = (Some(seconds), Some(r.id().to_owned()));
            }
        }
    }
    s.mean_s = (stays > 0).then(|| round3(total / f64::from(stays)));
    s.stopped_s = round3(stopped);
    s
}

fn add(counts: &mut BTreeMap<String, i64>, key: &str) {
    *counts.entry(key.to_owned()).or_default() += 1;
}

fn iso(t: Option<DateTime>) -> Option<String> {
    t.map(|t| t.to_string())
}
