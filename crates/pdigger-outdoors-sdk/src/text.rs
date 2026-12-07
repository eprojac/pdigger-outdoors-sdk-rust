//! Every sentence the SDK writes (SDK-DESIGN.md, 5 and 6): the same in every pDigger Outdoors SDK, byte for byte.
//!
//! These are the small parts: numbers, times and words. The results of the SDK say the rest themselves (`describe()`).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use crate::models::{
    Alignment, AlignmentStream, Cargo, CountBucket, Counts, Doubt, Event, GateCrossing, Load, Now, Place, Root, Stop,
    Stream, TrailerLoad, Visit, YardObject, ZoneStay,
};
use crate::report::Summary;
use crate::times::DateTime;

/// How many stops, passes and crossings of one visit are listed.
const SHOWN: usize = 3;
/// A live picture of a place that is older than this says so.
const OLD_S: f64 = 10.0;
/// What to do with the loads of a visit's beginning and end, for `load changes:` and the like.
const CHANGES: [(&str, &str); 3] =
    [("loaded_here", "loaded here"), ("unloaded_here", "unloaded here"), ("none", "no change")];

// ---- names ----------------------------------------------------------------------------------------------------------
/// What zones and gates are called, and which streams' clocks are not verified: the API's visits carry ids only.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Names {
    /// By place and zone.
    zones: HashMap<(String, String), String>,
    /// By place and gate.
    gates: HashMap<(String, String), String>,
    unverified: HashSet<String>,
}

impl Names {
    /// The names in these places and streams.
    pub fn of(places: &[Place], streams: &[Stream]) -> Self {
        let mut names = Self::default();
        for place in places {
            let key = |id: &str| (place.id.clone(), id.to_owned());
            for zone in &place.zones {
                names.zones.extend(said(&zone.name).map(|name| (key(&zone.id), name.to_owned())));
            }
            for gate in &place.gates {
                names.gates.extend(said(&gate.name).map(|name| (key(&gate.id), name.to_owned())));
            }
        }
        let nominal = streams.iter().filter(|s| s.clock.as_ref().is_some_and(|c| c.verified == Some(false)));
        names.unverified = nominal.map(|s| s.id.clone()).collect();
        names
    }

    /// No names.
    pub(crate) fn none() -> Arc<Self> {
        Arc::default()
    }

    /// A zone's name, or its id.
    pub fn zone<'a>(&'a self, place: Option<&str>, zone: &'a str) -> &'a str {
        called(&self.zones, place, zone)
    }

    /// A gate's name, or its id.
    pub fn gate<'a>(&'a self, place: Option<&str>, gate: &'a str) -> &'a str {
        called(&self.gates, place, gate)
    }

    /// Whether the times of a stream are nominal: its clock is not verified.
    pub fn is_unverified(&self, stream: &str) -> bool {
        self.unverified.contains(stream)
    }
}

fn called<'a>(names: &'a HashMap<(String, String), String>, place: Option<&str>, id: &'a str) -> &'a str {
    place.and_then(|place| names.get(&(place.to_owned(), id.to_owned()))).map_or(id, String::as_str)
}

// ---- numbers, words, times ------------------------------------------------------------------------------------------
/// A text that is there and not empty.
pub(crate) fn said(text: &Option<String>) -> Option<&str> {
    text.as_deref().filter(|text| !text.is_empty())
}

/// `x` with `d` decimals: `floor(|x| * 10^d + 0.5)` with the point put in, and a minus sign when the result is not zero.
/// At most 308 decimals; NaN, an infinity, or a number too large for its decimals is written as Rust writes it.
pub fn fmt(x: f64, d: usize) -> String {
    let d = d.min(308);
    let n = (x.abs() * 10f64.powi(d as i32) + 0.5).floor();
    if !n.is_finite() {
        return x.to_string();
    }
    let mut digits = format!("{n:0>width$.0}", width = d + 1);
    if d > 0 {
        digits.insert(digits.len() - d, '.');
    }
    if x < 0.0 && n != 0.0 { format!("-{digits}") } else { digits }
}

/// `x` as a whole number.
pub fn whole(x: f64) -> String {
    fmt(x, 0)
}

/// A share of 1 as `81 %`.
pub fn percent(share: f64) -> String {
    format!("{} %", whole(share * 100.0))
}

/// `floor(x * 1000 + 0.5) / 1000`.
pub(crate) fn round3(x: f64) -> f64 {
    (x * 1000.0 + 0.5).floor() / 1000.0
}

/// A code as words: `not_identifiable` is `not identifiable`.
pub fn words(code: &str) -> String {
    code.replace('_', " ")
}

/// `1 vehicle`, `0 vehicles`, `2 vehicles`.
pub fn count(n: i64, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

fn count_of(n: usize, one: &str, many: &str) -> String {
    count(n as i64, one, many)
}

/// `a`, `a and b`, `a, b and c`.
pub fn join_and<S: AsRef<str>>(items: &[S]) -> String {
    let items: Vec<&str> = items.iter().map(S::as_ref).collect();
    match items.as_slice() {
        [] => String::new(),
        [only] => (*only).to_owned(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}

/// `42 s`, `2 min 42 s`, `2 min`, `1 h 5 min`, `2 d 3 h`: whole seconds (halves up), then the largest two units (what is
/// left over is cut off).
pub fn duration(seconds: f64) -> String {
    let n = (seconds.max(0.0) + 0.5).floor() as u64;
    for (size, big, part, small) in [(86_400, "d", 3600, "h"), (3600, "h", 60, "min"), (60, "min", 1, "s")] {
        if n >= size {
            let (whole, rest) = (n / size, n % size / part);
            return if rest == 0 { format!("{whole} {big}") } else { format!("{whole} {big} {rest} {small}") };
        }
    }
    format!("{n} s")
}

/// `2026-12-03 05:31:20Z` (the milliseconds are cut off).
pub fn day_time(t: DateTime) -> String {
    let iso = t.to_string();
    format!("{} {}Z", &iso[..10], &iso[11..19])
}

/// `05:34:02Z` on the same UTC day as `beside`, else `2026-12-04 00:02:02Z`.
pub fn clock(t: DateTime, beside: DateTime) -> String {
    let s = day_time(t);
    if t.day() == beside.day() { s[11..].to_owned() } else { s }
}

/// `2026-12-03 05:31:20Z to 05:34:02Z`.
pub fn span(start: DateTime, end: DateTime) -> String {
    format!("{} to {}", day_time(start), clock(end, start))
}

/// The types there are, with their words for one and for several.
pub(crate) const NOUNS: [(&str, &str, &str); 13] = [
    ("semi_trailer", "semi-trailer", "semi-trailers"),
    ("straight_truck", "straight truck", "straight trucks"),
    ("pickup", "pickup truck", "pickup trucks"),
    ("car", "car", "cars"),
    ("utv", "UTV", "UTVs"),
    ("skid_steer", "skid-steer", "skid-steers"),
    ("wheel_loader", "wheel loader", "wheel loaders"),
    ("tractor", "tractor", "tractors"),
    ("forklift", "forklift", "forklifts"),
    ("other_machinery", "machine", "machines"),
    ("freight_rail_wagon", "rail wagon", "rail wagons"),
    ("locomotive", "locomotive", "locomotives"),
    ("human", "person", "people"),
];

/// The words for a type.
fn noun_words(type_: &str) -> Option<(&'static str, &'static str)> {
    NOUNS.iter().find(|(known, _, _)| *known == type_).map(|(_, one, several)| (*one, *several))
}

/// The word for a type; without one, for the kind.
pub fn noun(type_: Option<&str>, kind: Option<&str>) -> String {
    match (type_, kind) {
        (Some(type_), _) if !type_.is_empty() => noun_words(type_).map_or_else(|| words(type_), |w| w.0.to_owned()),
        (_, Some(kind)) if !kind.is_empty() => words(kind),
        _ => "object".to_owned(),
    }
}

/// The word for several of a type.
pub fn plural(type_: &str) -> String {
    noun_words(type_).map_or_else(|| format!("{}s", words(type_)), |w| w.1.to_owned())
}

/// `vehicles`, `people`, or both.
pub fn kind_words(kind: Option<&str>) -> String {
    match kind {
        None => "vehicles and people".to_owned(),
        Some("person") => "people".to_owned(),
        Some(kind) => format!("{}s", words(kind)),
    }
}

/// `a pickup`, `an excavator`.
fn a(word: &str) -> String {
    if word.starts_with(['a', 'e', 'i', 'o', 'A', 'E', 'I', 'O']) { format!("an {word}") } else { format!("a {word}") }
}

fn named(id: &str, name: &Option<String>) -> String {
    match said(name) {
        Some(name) if name != id => format!("{id} ({name})"),
        _ => id.to_owned(),
    }
}

/// How a place's cameras fit together.
fn alignment_words(state: &str) -> String {
    match state {
        "single" => "one camera, nothing to align".to_owned(),
        "learning" => "still learning how they fit together".to_owned(),
        "weak" => "only roughly aligned".to_owned(),
        "failed" => "not aligned".to_owned(),
        "off" => "not being aligned".to_owned(),
        _ => words(state),
    }
}

/// Why a camera is not aligned.
fn reason_words(reason: &str) -> String {
    match reason {
        "no_evidence" => "nothing seen by it and another camera yet".to_owned(),
        "few_objects" => "too few objects seen by it and another camera so far".to_owned(),
        "no_fit" => "no position fits enough of the objects it and another camera saw so far".to_owned(),
        "one_line" => "all that two cameras see goes along one line".to_owned(),
        "ambiguous" => "more than one position fits so far".to_owned(),
        "to_confirm" => "one position fits, more objects must confirm it".to_owned(),
        "not_met" => "one position fits, but the others do not see what it sees".to_owned(),
        "disagree" => "it does not agree with the others".to_owned(),
        "not_held" => "the position learned for it does not hold".to_owned(),
        _ => words(reason),
    }
}

/// What a doubt means (the unit sends the same words; these are for a unit that sends only the code).
pub(crate) fn doubt_text(code: &str) -> String {
    match code {
        "first_seen_inside" => "it was already inside when it was first seen".to_owned(),
        "still_here" => "it has not left yet".to_owned(),
        "lost_inside" => "it was last seen inside, not at an edge of the view".to_owned(),
        "stream_ended" => "the stream ended while it was there".to_owned(),
        "type_not_sure" => "its type is not sure".to_owned(),
        "load_not_sure" => "its load could not be read".to_owned(),
        "gap" => "it was out of sight for over 10 s".to_owned(),
        "mixed" => "the observed positions leave the object's identity uncertain".to_owned(),
        "split" => "it and another one were told as one for a while".to_owned(),
        "same_spot" => "another visit was in the same spot at the same time: the two may be one".to_owned(),
        "stitched" => "two stretches were joined by place and look".to_owned(),
        "one_camera" => "only one camera saw it where two should".to_owned(),
        "alignment" => "a camera that saw it did not fit the others".to_owned(),
        "merged" => "two objects turned out to be one".to_owned(),
        "pieces" => "near the camera it was boxed in pieces, and the pieces were joined to it".to_owned(),
        "camera_id_reused" => {
            "a camera reused its track ID and the interpreter separated the two vehicle tracks".to_owned()
        }
        _ => words(code),
    }
}

/// Whether a doubt is only a note: a visit can have it and be complete.
pub(crate) fn is_note(code: &str) -> bool {
    matches!(code, "one_camera" | "stitched" | "merged" | "pieces" | "camera_id_reused")
}

fn change_words(change: &str) -> String {
    CHANGES.iter().find(|(code, _)| *code == change).map_or_else(|| words(change), |(_, said)| (*said).to_owned())
}

/// Whether a key of `by_type` and `by_load` stands for "not known".
fn not_known(key: &str) -> bool {
    matches!(key, "" | "null" | "none" | "None" | "unknown")
}

// ---- loads and cargo ------------------------------------------------------------------------------------------------
/// `50-75 % full`, `loaded`, `empty`, `covered`, `not visible`; none when it is not known.
pub fn load_words(load: Option<&Load>) -> Option<String> {
    let load = load?;
    band_words(&load.state, load.band)
}

/// The load words of one trailer, as [`load_words`].
pub fn trailer_load_words(load: &TrailerLoad) -> Option<String> {
    band_words(&load.state, load.band)
}

fn band_words(state: &Option<String>, band: Option<[f64; 2]>) -> Option<String> {
    let state = said(state)?;
    Some(match (state, band) {
        ("loaded", Some([low, high])) => {
            let (low, high) = (whole(low), whole(high));
            if low == high { format!("{high} % full") } else { format!("{low}-{high} % full") }
        }
        ("hidden", _) => "not visible".to_owned(),
        _ => words(state),
    })
}

/// Each trailer's load, such as `front trailer 50-75 % full; rear trailer not visible`, when a rig's trailers are not
/// loaded alike or one of them cannot be seen ([`Load::per_trailer`]); none otherwise.
pub fn trailer_words(load: Option<&Load>) -> Option<String> {
    let rows = load.map_or(&[][..], |load| &load.per_trailer[..]);
    if rows.len() < 2 {
        return None;
    }
    let said: Vec<Option<String>> = rows.iter().map(trailer_load_words).collect();
    if said.iter().all(|words| *words == said[0]) && !rows.iter().any(|t| t.state.as_deref() == Some("hidden")) {
        return None;
    }
    let each = rows
        .iter()
        .zip(said)
        .map(|(t, words)| format!("{} trailer {}", t.position, words.as_deref().unwrap_or("not known")));
    Some(each.collect::<Vec<_>>().join("; "))
}

/// `14 block trays`, `about 14 block trays`, `bulk load`; none when there is nothing to say.
pub fn cargo_words(cargo: Option<&Cargo>) -> Option<String> {
    let cargo = cargo?;
    let kind = said(&cargo.kind)?;
    let what = match kind {
        "no_cargo_area" => return None,
        "block_trays" => "block trays".to_owned(),
        "bulk" => "bulk load".to_owned(),
        "empty_bed" => "empty bed".to_owned(),
        "covered" => "covered load".to_owned(),
        "closed_body" => "closed body".to_owned(),
        "other_cargo" => "other cargo".to_owned(),
        _ => words(kind),
    };
    Some(match (kind, cargo.count) {
        ("block_trays", None) => format!("{what}, number not known"),
        ("block_trays", Some(n)) => {
            format!("{}{}", if cargo.fixed { "" } else { "about " }, count(n, "block tray", "block trays"))
        }
        (_, None) => what,
        (_, Some(n)) => format!("{what}, {n}"),
    })
}

/// `81 % sure`.
fn sure_words(sure: f64) -> String {
    format!("{} sure", percent(sure))
}

/// ` (a, b)`, or nothing.
fn notes(notes: &[String]) -> String {
    if notes.is_empty() { String::new() } else { format!(" ({})", notes.join(", ")) }
}

/// One word in brackets, or nothing.
fn note(word: Option<String>) -> String {
    notes(word.as_slice())
}

/// What a visit's loads say.
#[derive(Debug, Default)]
pub(crate) struct LoadFacts {
    /// The load when it came, in words.
    pub(crate) came: Option<String>,
    /// The load when it left.
    pub(crate) left: Option<String>,
    /// The load of the visit as a whole.
    pub(crate) at_all: Option<String>,
    /// How sure: of the less sure of both readings, else of the only one.
    pub(crate) sure: Option<f64>,
    /// The report's line about it.
    pub(crate) line: Option<String>,
}

/// Whether it makes sense to ask for a visit's load: it has one, or it is a vehicle made to carry one.
pub(crate) fn has_load(v: &Visit) -> bool {
    let carries = matches!(v.type_.as_deref(), Some("semi_trailer" | "straight_truck" | "freight_rail_wagon"));
    v.load.is_some() || (v.kind.as_deref() == Some("vehicle") && carries)
}

/// The state of a visit's load, when it is known.
pub(crate) fn load_state(v: &Visit) -> Option<&str> {
    v.load.as_ref().and_then(|load| said(&load.state))
}

/// What a visit's loads say, and the line about them (none for a visit without any).
pub(crate) fn load_facts(v: &Visit) -> LoadFacts {
    let came = v.arrived.as_ref().and_then(|s| s.load.as_ref());
    let went = v.left.as_ref().and_then(|s| s.load.as_ref());
    let (a, b, at_all) = (load_words(came), load_words(went), load_words(v.load.as_ref()));
    if v.load.is_none() && a.is_none() && b.is_none() {
        return LoadFacts::default();
    }
    let sure_of = |load: Option<&Load>| load.and_then(|load| load.sure);
    let change = said(&v.load_change);
    let mut notes_: Vec<String> = change.map(change_words).into_iter().collect();
    let (what, sure) = match (&a, &b, &at_all) {
        (Some(a), Some(b), _) => {
            if change.is_none() {
                notes_.push("change not known".to_owned());
            }
            let same = a == b && change == Some("none");
            let what = if same { a.clone() } else { format!("{a} when it came, {b} when it left") };
            (what, sure_of(came).zip(sure_of(went)).map(|(came, went)| if went < came { went } else { came }))
        }
        (Some(a), None, _) => {
            let then = if v.state == "open" { "" } else { ", not known when it left" };
            (format!("{a} when it came{then}"), sure_of(came))
        }
        (None, Some(b), _) => (format!("not known when it came, {b} when it left"), sure_of(went)),
        (None, None, Some(load)) => (load.clone(), sure_of(v.load.as_ref())),
        (None, None, None) => ("not known".to_owned(), None),
    };
    notes_.extend(sure.map(sure_words));
    let line = Some(format!("load: {what}{}", notes(&notes_)));
    LoadFacts { came: a, left: b, at_all, sure, line }
}

// ---- visits ---------------------------------------------------------------------------------------------------------
/// The first line of a visit's report.
pub(crate) fn visit_line(v: &Visit) -> String {
    let stay = v.duration_s.map(duration);
    let when = match v.end {
        Some(end) if v.state != "open" => format!("{}{}", span(v.start, end), note(stay)),
        _ => format!("since {}{}", day_time(v.start), note(stay.map(|stay| format!("{stay} so far")))),
    };
    let status = match v.state.as_str() {
        "closed" if v.complete => "complete".to_owned(),
        "closed" => "not complete".to_owned(),
        "merged" => format!("part of {}", said(&v.merged_into).unwrap_or("another visit")),
        "open" => "still here".to_owned(),
        state => words(state),
    };
    format!("{} {}, {when}, {status}", noun(v.type_.as_deref(), v.kind.as_deref()), v.id)
}

fn looks(v: &Visit) -> Option<String> {
    let mut parts = Vec::new();
    if let Some(colors) = &v.colors {
        parts.extend(said(&colors.cab).map(|color| format!("{} cab", words(color))));
        parts.extend(said(&colors.body).map(|color| format!("{} body", words(color))));
    }
    parts.extend(v.trailers.map(|n| if n == 0 { "no trailer".to_owned() } else { count(n, "trailer", "trailers") }));
    if let Some(person) = &v.person {
        for (worn, what) in [(person.hi_vis, "hi-vis vest"), (person.hard_hat, "hard hat")] {
            parts.extend(worn.map(|worn| if worn { what.to_owned() } else { format!("no {what}") }));
        }
        parts.extend(said(&person.posture).map(words));
    }
    (!parts.is_empty()).then(|| format!("looks: {}", parts.join(", ")))
}

/// Later than any time, in milliseconds.
const WITHOUT_END: i64 = 1_000_000_000_000_000;

/// How long a stay and a stop overlap, in milliseconds; below 0 when they do not. One without an end goes on.
fn overlap_ms(stay: &ZoneStay, stop: &Stop) -> i64 {
    let end = stay.end.into_iter().chain(stop.end).min().map_or(WITHOUT_END, DateTime::ms);
    end - stay.start.max(stop.start).ms()
}

/// Whether the whole vehicle stood inside the stop's zone, as the stay in that zone says that overlaps the stop the longest
/// (the first of equal ones).
pub(crate) fn whole_vehicle(v: &Visit, stop: &Stop) -> Option<bool> {
    let mut best = (-1, None);
    for stay in v.zones.iter().filter(|stay| Some(&stay.zone) == stop.zone.as_ref()) {
        let overlap = overlap_ms(stay, stop);
        if overlap > best.0 {
            best = (overlap, stay.whole);
        }
    }
    best.1
}

/// The stays in a zone in which the visit did not stop meanwhile.
pub(crate) fn passes(v: &Visit) -> Vec<&ZoneStay> {
    let stopped = |z: &ZoneStay| v.stops.iter().any(|s| s.zone.as_ref() == Some(&z.zone) && overlap_ms(z, s) >= 0);
    v.zones.iter().filter(|z| !stopped(z)).collect()
}

/// The longest ones (the earlier of equal ones), as many as are shown, in their order; and the seconds of all the others.
/// Seconds that are none (NaN, infinite) count as 0.
fn longest<T>(items: &[T], seconds: impl Fn(&T) -> Option<f64>) -> (Vec<&T>, f64) {
    let seconds = |i: &usize| seconds(&items[*i]).filter(|s| s.is_finite()).unwrap_or(0.0);
    let mut order: Vec<usize> = (0..items.len()).collect();
    order.sort_by(|i, j| seconds(j).partial_cmp(&seconds(i)).unwrap_or(std::cmp::Ordering::Equal));
    let mut others = order.split_off(items.len().min(SHOWN));
    order.sort_unstable();
    others.sort_unstable();
    (order.iter().map(|i| &items[*i]).collect(), others.iter().fold(0.0, |sum, i| sum + seconds(i)))
}

fn stop_line(v: &Visit, s: &Stop, names: &Names) -> String {
    let line = match s.end {
        None => format!("standing since {}", clock(s.start, v.start)),
        Some(_) => format!("stopped {}", duration(s.duration_s.unwrap_or(0.0))),
    };
    let Some(zone) = said(&s.zone) else { return line };
    let inside = if v.kind.as_deref() == Some("person") { None } else { whole_vehicle(v, s) };
    let part = match inside {
        None => "",
        Some(true) => ", whole vehicle on it",
        Some(false) => ", not the whole vehicle on it",
    };
    format!("{line} on {}{part}", names.zone(v.place.as_deref(), zone))
}

fn pass_line(v: &Visit, z: &ZoneStay, names: &Names) -> String {
    let how_long = match z.end {
        None => format!("since {}", clock(z.start, v.start)),
        Some(_) => format!("for {}", duration(z.duration_s.unwrap_or(0.0))),
    };
    format!("on {} {how_long}, no stop there", names.zone(v.place.as_deref(), &z.zone))
}

fn gate_line(v: &Visit, g: &GateCrossing, names: &Names) -> String {
    let what = said(&g.gate).map_or("a camera's line", |gate| names.gate(v.place.as_deref(), gate));
    format!("crossed {what} at {}{}", clock(g.time, v.start), note(said(&g.direction).map(words)))
}

/// Why a visit is not complete, and its notes. That an open one has not left yet goes without saying.
pub(crate) fn visit_doubts(v: &Visit) -> (Vec<&Doubt>, Vec<&Doubt>) {
    let said: Vec<&Doubt> = v.doubts.iter().filter(|d| v.state != "open" || d.code != "still_here").collect();
    let mut why: Vec<&Doubt> = said.iter().copied().filter(|d| !v.complete && !is_note(&d.code)).collect();
    if why.is_empty() && !v.complete && v.state != "open" {
        why.clone_from(&said);
    }
    let further = v.notes.iter().filter(|note| said.iter().all(|d| d.code != note.code));
    let notes = said.iter().copied().filter(|d| !why.contains(d)).chain(further).collect();
    (why, notes)
}

/// What these doubts say.
pub fn doubt_words<'a>(doubts: impl IntoIterator<Item = &'a Doubt>) -> Vec<String> {
    doubts.into_iter().map(|d| said(&d.text).map_or_else(|| doubt_text(&d.code), str::to_owned)).collect()
}

/// The streams that saw the visit, each once, in the order sent.
pub(crate) fn visit_cameras(v: &Visit) -> Vec<&str> {
    let mut streams: Vec<&str> = Vec::new();
    for camera in &v.cameras {
        if !streams.contains(&camera.stream.as_str()) {
            streams.push(&camera.stream);
        }
    }
    streams
}

/// `and 2 more stops, 40 s in all`, when there are more than are shown.
fn more(n: usize, one: &str, many: &str, seconds: f64) -> Option<String> {
    (n > SHOWN).then(|| format!("and {}, {} in all", count_of(n - SHOWN, one, many), duration(seconds)))
}

/// The report of a visit: a line for the visit, then one for each thing to know about it, indented two spaces.
pub(crate) fn describe_visit(v: &Visit, names: &Names) -> String {
    let mut lines: Vec<String> = looks(v).into_iter().chain(load_facts(v).line).collect();
    lines.extend(trailer_words(v.load.as_ref()).map(|each| format!("load by trailer: {each}")));
    lines.extend(cargo_words(v.cargo.as_ref()).map(|cargo| format!("cargo: {cargo}")));
    let (stops, seconds) = longest(&v.stops, |s| s.duration_s);
    lines.extend(stops.into_iter().map(|s| stop_line(v, s, names)));
    lines.extend(more(v.stops.len(), "more stop", "more stops", seconds));
    let through = passes(v);
    let (shown, seconds) = longest(&through, |z| z.duration_s);
    lines.extend(shown.into_iter().map(|z| pass_line(v, z, names)));
    lines.extend(more(through.len(), "more pass", "more passes", seconds));
    lines.extend(v.gates.iter().take(SHOWN).map(|g| gate_line(v, g, names)));
    if v.gates.len() > SHOWN {
        lines.push(format!("and {}", count_of(v.gates.len() - SHOWN, "more crossing", "more crossings")));
    }
    let cameras = visit_cameras(v);
    if !cameras.is_empty() {
        lines.push(format!("seen by {}: {}", count_of(cameras.len(), "camera", "cameras"), cameras.join(", ")));
    }
    if v.state != "merged" {
        let (why, notes) = visit_doubts(v);
        let head = if v.state == "open" { "so far in doubt" } else { "not complete because" };
        for (head, doubts) in [(head, why), ("note", notes)] {
            if !doubts.is_empty() {
                lines.push(format!("{head}: {}", doubt_words(doubts).join("; ")));
            }
        }
    }
    let nominal: Vec<&str> = cameras.into_iter().filter(|camera| names.is_unverified(camera)).collect();
    match nominal.as_slice() {
        [] => {}
        [one] => lines.push(format!("times are nominal: the clock of {one} is not verified")),
        all => lines.push(format!("times are nominal: the clocks of {} are not verified", join_and(all))),
    }
    let mut out = visit_line(v);
    for line in lines {
        out.push_str("\n  ");
        out.push_str(&line);
    }
    out
}

// ---- events ---------------------------------------------------------------------------------------------------------
/// What happened, without its time.
fn event_sentence(e: &Event, names: &Names) -> String {
    let place = e.place.as_deref();
    let who = [&e.visit, &e.object, &e.stream, &e.place].into_iter().find_map(said).unwrap_or("something");
    let zone = said(&e.zone).map(|zone| names.zone(place, zone)).filter(|zone| !zone.is_empty());
    let after = e.duration_s.map(|s| format!(" after {}", duration(s))).unwrap_or_default();
    let with_zone = |word: &str| zone.map(|zone| format!(" {word} {zone}")).unwrap_or_default();
    let sentence = match e.kind.as_str() {
        "arrived" if e.seen == Some(false) => Some(format!("{who} first seen, already inside")),
        "arrived" => Some(format!("{who} arrived")),
        "left" if e.seen == Some(false) => Some(format!("{who} lost from view{after}")),
        "left" => Some(format!("{who} left{after}")),
        "moving" => Some(format!("{who} moved off{}{after}", with_zone("from"))),
        "stopped" => Some(format!("{who} stopped{}", with_zone("on"))),
        "reversing" => Some(format!("{who} is reversing")),
        "entered" => zone.map(|zone| format!("{who} entered {zone}")),
        "exited" => zone.map(|zone| format!("{who} left {zone}{after}")),
        "crossed" => {
            let gate = said(&e.gate).map(|gate| names.gate(place, gate).to_owned());
            let what = gate.or_else(|| said(&e.stream).map(|stream| format!("the line of {stream}")));
            what.map(|what| format!("{who} crossed {what}{}", note(said(&e.direction).map(words))))
        }
        "load" => match e.load_change.as_deref() {
            Some(change @ ("loaded_here" | "unloaded_here")) => Some(format!("{who} was {}", change_words(change))),
            _ => load_words(e.load.as_ref()).map(|load| {
                let sure = e.load.as_ref().and_then(|load| load.sure);
                format!("{who}: load {load}{}", note(sure.map(sure_words)))
            }),
        },
        "type" => said(&e.type_).map(|type_| format!("{who} is {}", a(&noun(Some(type_), None)))),
        "cargo" => cargo_words(e.cargo.as_ref()).map(|cargo| format!("{who} carries {cargo}")),
        "stream_up" | "stream_down" => {
            let change = if e.kind == "stream_up" { "started" } else { "stopped" };
            let reason = said(&e.reason).map(str::to_owned);
            Some(format!("stream {} {change}{}", said(&e.stream).unwrap_or(who), note(reason)))
        }
        "aligned" | "alignment_weak" => {
            let state = said(&e.state).unwrap_or(if e.kind == "aligned" { "aligned" } else { "weak" });
            Some(format!("{}: cameras {}", said(&e.place).unwrap_or(who), alignment_words(state)))
        }
        _ => None,
    };
    sentence.unwrap_or_else(|| format!("{who}: {}", said(&e.text).map_or_else(|| words(&e.kind), str::to_owned)))
}

/// One line: the time, and what happened.
pub(crate) fn describe_event(e: &Event, names: &Names) -> String {
    format!("{} {}", day_time(e.time), event_sentence(e, names))
}

// ---- now ------------------------------------------------------------------------------------------------------------
/// The first line of what is at a place.
pub(crate) fn now_line(n: &Now) -> String {
    let Some(time) = n.time else { return format!("{}: no data yet", n.place) };
    let mode = match n.age_s {
        _ if !n.live => "from history".to_owned(),
        Some(age) if age > OLD_S => format!("live, {} old", duration(age)),
        _ => "live".to_owned(),
    };
    let what = vehicles_and_people(n.vehicles, n.people).join(", ");
    let what = if what.is_empty() { "nothing there" } else { &what };
    format!("{}, {}, {mode}: {what}", n.place, day_time(time))
}

/// How many of both, those that are not 0.
fn vehicles_and_people(vehicles: i64, people: i64) -> Vec<String> {
    let counts = [(vehicles, "vehicle", "vehicles"), (people, "person", "people")];
    counts.into_iter().filter(|(n, ..)| *n != 0).map(|(n, one, many)| count(n, one, many)).collect()
}

fn object_line(n: &Now, o: &YardObject, names: &Names) -> String {
    let place = Some(n.place.as_str());
    let mut parts = vec![format!("{} {}", noun(o.type_.as_deref(), o.kind.as_deref()), o.id)];
    let speed = o.speed_mps.map(|speed| fmt(speed, 1)).filter(|speed| speed != "0.0");
    match (said(&o.state), speed, o.since.zip(n.time)) {
        (Some("moving"), Some(speed), _) => parts.push(format!("moving at {speed} m/s")),
        (Some("standing"), _, Some((since, time))) => {
            parts.push(format!("standing for {}", duration(time.seconds_since(since))));
        }
        (None | Some("unknown"), ..) => {}
        (Some(state), ..) => parts.push(words(state)),
    }
    if !o.zones.is_empty() {
        let zones: Vec<&str> = o.zones.iter().map(|zone| names.zone(place, zone)).collect();
        parts.push(format!("on {}", join_and(&zones)));
    }
    parts.extend(load_words(o.load.as_ref()).map(|load| {
        let alone = load.starts_with(|c: char| c.is_ascii_digit()) || load == "loaded" || load == "empty";
        if alone { load } else { format!("load {load}") }
    }));
    parts.extend(cargo_words(o.cargo.as_ref()));
    if !o.cameras.is_empty() {
        parts.push(format!("seen by {}", join_and(&o.cameras)));
    } else if let Some(seen) = o.seen {
        parts.push(format!("last seen {}", clock(seen, n.time.unwrap_or(seen))));
    }
    parts.join(", ")
}

/// A line for the place, one for everything there, and one when the cameras are not aligned.
pub(crate) fn describe_now(n: &Now, names: &Names) -> String {
    let mut lines = vec![now_line(n)];
    lines.extend(n.objects.iter().map(|o| format!("  {}", object_line(n, o, names))));
    if let Some(state @ ("learning" | "weak" | "failed" | "off")) =
        n.alignment.as_ref().and_then(|a| a.state.as_deref())
    {
        lines.push(format!("  cameras {}", alignment_words(state)));
    }
    lines.join("\n")
}

// ---- alignment, streams, places -------------------------------------------------------------------------------------
/// The first line of an alignment.
pub(crate) fn alignment_line(a: &Alignment) -> String {
    let what = alignment_words(&a.state);
    if a.state == "single" {
        return format!("{}: {what}", a.place);
    }
    let cameras = match a.streams.len() {
        0 => String::new(),
        n => format!("{}, ", count_of(n, "camera", "cameras")),
    };
    let against = said(&a.reference).map(|stream| format!(", measured against {stream}")).unwrap_or_default();
    format!("{}: {cameras}{what}{against}", a.place)
}

fn member_line(s: &AlignmentStream, units: Option<&str>) -> String {
    let state = match said(&s.state) {
        Some("weak") => "roughly aligned".to_owned(),
        Some("learning") => "still learning".to_owned(),
        state => words(state.unwrap_or("unknown")),
    };
    let mut parts = vec![format!("{state}{}", note(said(&s.reason).map(reason_words)))];
    let unit = if matches!(units, None | Some("m")) { "m" } else { "units" };
    if let Some((d, after)) = s.disagreement.as_ref().and_then(|d| Some((d, d.after?))) {
        let before = note(d.before.map(|before| format!("{} {unit} before", fmt(before, 2))));
        parts.push(format!("typically {} {unit} apart{before}", fmt(after, 2)));
        parts.extend(d.p90.map(|p90| format!("9 in 10 under {} {unit}", fmt(p90, 2))));
    }
    match (s.clock_state.as_deref(), s.clock_offset_s) {
        (Some("measured"), Some(offset)) => {
            let offset = fmt(offset, 2);
            parts.push(format!("clock {}{offset} s", if offset.starts_with('-') { "" } else { "+" }));
        }
        (Some("not_identifiable"), _) => parts.push("clock difference not measurable".to_owned()),
        _ => {}
    }
    let counted = !(said(&s.state) == Some("learning") && s.shared_objects == Some(0)); // (once a position fits)
    if let (Some(n), true) = (s.shared_objects, counted) {
        let how_long = s.shared_s.map(duration).filter(|how_long| how_long != "0 s");
        let how_long = how_long.map(|how_long| format!(" in {how_long}")).unwrap_or_default();
        parts.push(format!("{}{how_long}", count(n, "shared object", "shared objects")));
    }
    format!("{}: {}", s.stream, parts.join(", "))
}

/// A line for the place, and one for every stream tied to its reference.
pub(crate) fn describe_alignment(a: &Alignment) -> String {
    let mut lines = vec![alignment_line(a)];
    if a.state != "single" && a.state != "off" {
        let members = a.streams.iter().filter(|s| s.role.as_deref() != Some("reference"));
        lines.extend(members.map(|s| format!("  {}", member_line(s, a.units.as_deref()))));
    }
    lines.join("\n")
}

/// One line for a stream.
pub(crate) fn describe_stream(s: &Stream) -> String {
    let kind = said(&s.kind).map_or_else(|| "stream".to_owned(), words);
    let mut parts = vec![said(&s.place).map_or(kind.clone(), |place| format!("{kind} at {place}"))];
    parts.extend(said(&s.state).map(|state| match state {
        "replaying" => "being replayed".to_owned(),
        _ => words(state),
    }));
    parts.extend(s.fps.map(|fps| format!("{} pictures a second", fmt(fps, 1))));
    parts.extend(s.start.zip(s.end).map(|(start, end)| format!("data {}", span(start, end))));
    parts.extend(s.visits.map(|n| count(n, "visit", "visits")));
    if s.clock.as_ref().is_some_and(|clock| clock.verified == Some(false)) {
        parts.push("times are nominal".to_owned());
    }
    format!("{}: {}", named(&s.id, &s.name), parts.join(", "))
}

/// One line for a place.
pub(crate) fn describe_place(p: &Place) -> String {
    let streams = note((!p.streams.is_empty()).then(|| p.streams.join(", ")));
    let mut parts = vec![format!("{}{streams}", count_of(p.streams.len(), "stream", "streams"))];
    let state = p.alignment.as_ref().and_then(|a| said(&a.state)).filter(|state| *state != "single");
    parts.extend(state.map(alignment_words));
    let zones = p.zones.iter().map(|z| said(&z.name).unwrap_or(&z.id)).collect();
    let gates = p.gates.iter().map(|g| said(&g.name).unwrap_or(&g.id)).collect();
    let lists: [(&str, &str, Vec<&str>); 2] = [("zone", "zones", zones), ("gate", "gates", gates)];
    for (one, many, names) in lists {
        if !names.is_empty() {
            parts.push(format!("{} {}", if names.len() == 1 { one } else { many }, join_and(&names)));
        }
    }
    format!("{}: {}", named(&p.id, &p.name), parts.join(", "))
}

/// One line for the unit.
pub(crate) fn describe_root(r: &Root) -> String {
    let api = said(&r.api).unwrap_or("API");
    let mut parts = vec![named(said(&r.unit_id).unwrap_or("unit"), &r.unit_name)];
    parts.push(said(&r.version).map_or_else(|| api.to_owned(), |version| format!("{api} {version}")));
    if let Some((model, name)) = r.model.as_ref().and_then(|model| Some((model, said(&model.name)?))) {
        let version = said(&model.version).filter(|version| *version != name);
        parts.push(version.map_or_else(|| format!("model {name}"), |version| format!("model {name} {version}")));
    }
    parts.join(", ")
}

/// One line for a picture.
pub(crate) fn describe_picture(source: &str, time: Option<DateTime>, size: usize) -> String {
    let when = time.map(|time| format!(", {}", day_time(time))).unwrap_or_default();
    format!("picture of {source}{when}, {}", count_of(size, "byte", "bytes"))
}

/// One line for a recording: of which unit (id and name), how many places, streams, messages and visits, the time.
pub(crate) fn describe_recording(
    unit: (Option<&str>, &Option<String>),
    numbers: [usize; 4],
    time: Option<(DateTime, DateTime)>,
) -> String {
    let whose = unit.0.filter(|id| !id.is_empty()).map(|id| format!(" of {}", named(id, unit.1))).unwrap_or_default();
    let words = [("place", "places"), ("stream", "streams"), ("message", "messages"), ("visit", "visits")];
    let mut parts: Vec<String> = numbers.iter().zip(words).map(|(n, (one, many))| count_of(*n, one, many)).collect();
    parts.extend(time.map(|(start, end)| span(start, end)));
    format!("recording{whose}: {}", parts.join(", "))
}

/// One line for a recording that was written.
pub(crate) fn describe_saved(path: &str, messages: i64, kinds: &BTreeMap<String, i64>) -> String {
    let parts: Vec<String> = ranked(kinds).into_iter().map(|(kind, n)| format!("{} {n}", words(kind))).collect();
    format!("saved {} to {path}{}", count(messages, "message", "messages"), notes(&parts))
}

// ---- counts and summary ---------------------------------------------------------------------------------------------
/// By number, the most first; equal numbers by key.
pub fn ranked(counts: &BTreeMap<String, i64>) -> Vec<(&str, i64)> {
    let mut all: Vec<(&str, i64)> = counts.iter().map(|(key, n)| (key.as_str(), *n)).collect();
    all.sort_by_key(|(_, n)| std::cmp::Reverse(*n)); // stable: equal numbers stay in the order of their keys
    all
}

/// `4 semi-trailers, 1 car, 2 not known`: the known ones that there are, ranked, and all that is not known.
fn known_list(counts: &BTreeMap<String, i64>, say: impl Fn(&str, i64) -> String) -> String {
    let known = ranked(counts).into_iter().filter(|(key, n)| !not_known(key) && *n > 0);
    let mut parts: Vec<String> = known.map(|(key, n)| say(key, n)).collect();
    let unknown: i64 = counts.iter().filter(|(key, _)| not_known(key)).map(|(_, n)| n).sum();
    if unknown > 0 {
        parts.push(format!("{unknown} not known"));
    }
    parts.join(", ")
}

fn type_list(counts: &BTreeMap<String, i64>) -> String {
    known_list(counts, |type_, n| count(n, &noun(Some(type_), None), &plural(type_)))
}

/// `3 loaded, 2 empty, 1 not visible, 2 not known`.
fn load_list(counts: &BTreeMap<String, i64>) -> String {
    known_list(counts, |state, n| {
        format!("{n} {}", if state == "hidden" { "not visible".to_owned() } else { words(state) })
    })
}

/// `, stay 6 min 3 s on average, 1 h 12 min at most`.
fn stay(b: &CountBucket) -> String {
    let mean = b.mean_s.map(|s| format!("{} on average", duration(s)));
    let longest = b.longest_s.map(|s| format!("{} at most", duration(s)));
    let parts: Vec<String> = mean.into_iter().chain(longest).collect();
    if parts.is_empty() { String::new() } else { format!(", stay {}", parts.join(", ")) }
}

/// A line with the totals, the types, the loads, and (of several) one for every stretch in which something came or left.
pub(crate) fn describe_counts(c: &Counts) -> String {
    let mut head = vec![said(&c.place).unwrap_or("all places").to_owned(), kind_words(c.kind.as_deref())];
    head.extend(c.start.zip(c.end).map(|(start, end)| span(start, end)));
    let came_and_left = |b: &CountBucket| format!("{} came, {} left", b.arrived, b.left);
    let mut lines = vec![format!("{}: {}{}", head.join(", "), came_and_left(&c.total), stay(&c.total))];
    let lists = [("types", type_list(&c.total.by_type)), ("loads", load_list(&c.total.by_load))];
    lines
        .extend(lists.into_iter().filter(|(_, list)| !list.is_empty()).map(|(what, list)| format!("  {what}: {list}")));
    if c.buckets.len() > 1 {
        for b in c.buckets.iter().filter(|b| b.arrived != 0 || b.left != 0) {
            lines
                .extend(b.start.zip(b.end).map(|(start, end)| format!("  {}: {}", span(start, end), came_and_left(b))));
        }
    }
    lines.join("\n")
}

/// A few lines about many visits.
pub(crate) fn describe_summary(s: &Summary) -> String {
    if s.visits == 0 {
        return "no visits".to_owned();
    }
    let kinds = vehicles_and_people(s.vehicles, s.people);
    let kinds = if kinds.is_empty() { "kind not known".to_owned() } else { join_and(&kinds) };
    let when = s.first.zip(s.last).map(|(first, last)| format!(", {}", span(first, last))).unwrap_or_default();
    let mut lines = vec![format!("{} ({kinds}){when}", count(s.visits, "visit", "visits"))];
    let open = if s.open == 0 { String::new() } else { format!(", {} still here", s.open) };
    lines.push(format!("{} finished ({} complete, {} not complete){open}", s.closed, s.complete, s.not_complete));
    if !s.types.is_empty() {
        lines.push(format!("types: {}", type_list(&s.types)));
    }
    if !s.loads.is_empty() {
        lines.push(format!("loads: {}", load_list(&s.loads)));
    }
    let changes = CHANGES.into_iter().chain([("unknown", "not known")]);
    let changes = changes.filter_map(|(code, said)| Some(format!("{} {said}", s.load_changes.get(code)?)));
    let changes: Vec<String> = changes.collect();
    if !changes.is_empty() {
        lines.push(format!("load changes: {}", changes.join(", ")));
    }
    if let (Some(mean), Some(longest), Some(id)) = (s.mean_s, s.longest_s, &s.longest_id) {
        lines.push(format!("stay: {} on average, {} at most ({id})", duration(mean), duration(longest)));
    }
    let list = |counts: &BTreeMap<String, i64>, say: &dyn Fn(&str, i64) -> String| -> Vec<String> {
        ranked(counts).into_iter().map(|(key, n)| say(key, n)).collect()
    };
    if s.stops > 0 {
        let zones = list(&s.stop_zones, &|zone, n| format!("{n} on {zone}"));
        lines.push(format!("stops: {}, {} in all{}", s.stops, duration(s.stopped_s), notes(&zones)));
    }
    for (what, counts) in [("cameras", &s.cameras), ("places", &s.places)] {
        if !counts.is_empty() {
            lines.push(format!("{what}: {}", list(counts, &|key, n| format!("{key} {n}")).join(", ")));
        }
    }
    if !s.doubts.is_empty() {
        let why = list(&s.doubts, &|code, n| format!("{n} because {}", doubt_text(code)));
        lines.push(format!("not complete: {}", why.join("; ")));
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Seconds that are none count as 0: the order is a true order (sorting may panic on one that is not).
    #[test]
    fn the_longest_of_seconds_that_are_none() {
        let seconds = [f64::NAN, 1.0, 2.0, 3.0, f64::INFINITY, 4.0];
        let (shown, others) = longest(&seconds, |s| Some(*s));
        assert_eq!((shown, others), (vec![&2.0, &3.0, &4.0], 1.0));
    }
}
