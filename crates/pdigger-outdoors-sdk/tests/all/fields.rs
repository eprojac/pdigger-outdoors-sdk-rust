//! Every field of every model says what the unit sent, and nothing when it sent nothing. What a model holds is read from its
//! `{:?}` text, so a field that is added later is checked too.

use std::collections::BTreeSet;

use pdigger_outdoors_sdk::DateTime;
use serde_json::{Value, json};

use crate::models::{MODELS, read_model};
use crate::support::{fixture, items, load, read};

const T: &str = "2026-12-03T05:31:20.250Z";

/// What `{:?}` writes of a value.
#[derive(Debug)]
enum Held {
    Word(String),
    Text(String),
    List(Vec<Held>),
    Map(Vec<(Held, Held)>),
    Tuple(String, Vec<Held>),
    Object(String, Vec<(String, Held)>),
}

/// Reads such a text.
struct Reader<'a>(&'a str);

impl<'a> Reader<'a> {
    fn eat(&mut self, piece: &str) -> bool {
        self.0 = self.0.trim_start_matches([' ', ',']);
        let rest = self.0.strip_prefix(piece);
        self.0 = rest.unwrap_or(self.0);
        rest.is_some()
    }

    fn word(&mut self) -> String {
        let end = self.0.find(|c: char| !(c.is_alphanumeric() || "_+-.".contains(c))).unwrap_or(self.0.len());
        let (word, rest) = self.0.split_at(end);
        self.0 = rest;
        word.to_owned()
    }

    fn text(&mut self) -> String {
        let mut text = String::new();
        let mut rest = self.0.chars();
        loop {
            match rest.next().unwrap() {
                '"' => break,
                '\\' => text.push(rest.next().unwrap()),
                c => text.push(c),
            }
        }
        self.0 = rest.as_str();
        text
    }

    fn until<T>(&mut self, end: &str, item: impl Fn(&mut Self) -> T) -> Vec<T> {
        let mut all = Vec::new();
        while !self.eat(end) {
            all.push(item(self));
        }
        all
    }

    fn after<T>(&mut self, key: T) -> (T, Held) {
        assert!(self.eat(":"), "{}", self.0);
        (key, self.value())
    }

    fn value(&mut self) -> Held {
        if self.eat("\"") {
            return Held::Text(self.text());
        }
        if self.eat("[") {
            return Held::List(self.until("]", Self::value));
        }
        if self.eat("{") {
            return Held::Map(self.until("}", |r| {
                let key = r.value();
                r.after(key)
            }));
        }
        let word = self.word();
        if self.eat("(") {
            return Held::Tuple(word, self.until(")", Self::value));
        }
        if self.eat("{") {
            return Held::Object(
                word,
                self.until("}", |r| {
                    let key = r.word();
                    r.after(key)
                }),
            );
        }
        Held::Word(word)
    }
}

/// Whether a value is more than nothing, `false`, 0 or empty.
fn something(held: &Held) -> bool {
    match held {
        Held::Word(word) => !["None", "false", "0", "0.0", "-0.0"].contains(&word.as_str()),
        Held::Text(text) => !text.is_empty(),
        Held::List(items) => !items.is_empty(),
        Held::Map(items) => !items.is_empty(),
        Held::Tuple(_, items) => items.iter().all(something),
        Held::Object(..) => true,
    }
}

/// Where the unit's JSON has a field: under its own name, or elsewhere.
fn path(model: &str, field: &str, sent: &Value) -> String {
    let more = ["seen", "duration_s", "direction", "type", "load", "load_change", "cargo", "state", "reason"];
    let name = field.trim_end_matches('_');
    match (model, name) {
        ("Stream" | "Place" | "Counts" | "RecordingHeader", "start") => "/from".to_owned(),
        ("Stream" | "Place" | "Counts" | "RecordingHeader", "end") => "/to".to_owned(),
        ("YardObject" | "FrameObject", "x" | "y") => format!("/position/{name}"),
        ("Event", "duration_s") if sent["kind"] == "moving" => "/data/stopped_s".to_owned(),
        ("Event", name) if more.contains(&name) => format!("/data/{name}"),
        ("AlignmentStream", "disagreement") => "/disagreement_m".to_owned(),
        ("Root" | "RecordingHeader", "unit_id" | "unit_name") => name.replace("unit_", "/unit/"),
        _ => format!("/{name}"),
    }
}

#[derive(Default)]
struct Fields {
    all: BTreeSet<String>,
    /// Those that held something.
    seen: BTreeSet<String>,
}

impl Fields {
    /// Reads a model, and checks what it says.
    fn model(&mut self, name: &str, sent: &Value) {
        let (again, text) = read_model(name, sent).unwrap();
        assert_eq!(again, *sent);
        assert!(self.says(&Reader(&text).value(), sent), "{text}");
    }

    /// Whether a value is what the unit sent.
    fn says(&mut self, held: &Held, sent: &Value) -> bool {
        match (held, sent) {
            (Held::Tuple(..), Value::Null) => false,
            (held, Value::Null) => !something(held),
            (Held::Tuple(name, inner), sent) if name == "Some" => self.says(&inner[0], sent),
            (Held::Tuple(name, inner), Value::String(sent)) if name == "DateTime" => {
                matches!(&inner[..], [Held::Word(ms)] if DateTime::from_ms(ms.parse().unwrap()).to_string() == *sent)
            }
            (Held::Object(name, fields), sent) => {
                self.fields(name, fields, sent);
                sent.is_object()
            }
            (Held::List(held), Value::Array(sent)) => {
                held.len() == sent.len() && held.iter().zip(sent).all(|(held, sent)| self.says(held, sent))
            }
            (Held::Map(held), Value::Object(sent)) => {
                let mut each = held.iter().map(|(key, held)| match key {
                    Held::Text(key) => sent.get(key).is_some_and(|sent| self.says(held, sent)),
                    _ => false,
                });
                held.len() == sent.len() && each.all(|says| says)
            }
            // a neural network is an object, or a name
            (Held::Text(text), Value::Object(sent)) => sent["name"] == **text,
            (Held::Text(text), Value::String(sent)) => text == sent,
            // the id of an event may be a number
            (Held::Text(text), Value::Number(sent)) => *text == sent.to_string(),
            (Held::Word(word), Value::Bool(sent)) => *word == sent.to_string(),
            (Held::Word(word), Value::Number(sent)) => word.parse::<f64>().ok() == sent.as_f64(),
            _ => false,
        }
    }

    fn fields(&mut self, model: &str, fields: &[(String, Held)], sent: &Value) {
        for (field, held) in fields.iter().filter(|(field, _)| !["raw", "names", "data"].contains(&field.as_str())) {
            let name = format!("{model}.{field}");
            let sent = sent.pointer(&path(model, field, sent)).unwrap_or(&Value::Null);
            assert!(self.says(held, sent), "{name}: {held:?} is not {sent}");
            if something(held) {
                self.seen.insert(name.clone());
            }
            self.all.insert(name);
        }
    }
}

/// The model that an operation's reply, or each item of its list, is read as.
const READ_AS: [(&str, &str); 15] = [
    ("getRoot", "Root"),
    ("getHealth", "Health"),
    ("listStreams", "Stream"),
    ("getStream", "Stream"),
    ("listStreamFrames", "Frame"),
    ("getFrame", "Frame"),
    ("listPlaces", "Place"),
    ("getPlace", "Place"),
    ("getNow", "Now"),
    ("getAlignment", "Alignment"),
    ("listVisits", "Visit"),
    ("getVisit", "Visit"),
    ("getVisitPath", "Path"),
    ("listEvents", "Event"),
    ("getCounts", "Counts"),
];

#[test]
fn every_field_says_what_the_unit_sent() {
    let mut fields = Fields::default();
    let person = json!({"hi_vis": true, "hard_hat": true, "posture": "standing"});
    let notes = json!([{"code": "identity"}]);
    fields.model("Visit", &json!({"id": "v", "state": "open", "start": T, "notes": notes, "person": person}));
    let data = json!({
        "stopped_s": 5.5, "load": {"state": "full"}, "load_change": "filled", "cargo": {"kind": "trays", "count": 2},
        "state": "weak", "reason": "few",
    });
    fields.model("Event", &json!({"id": 5, "time": T, "kind": "moving", "data": data}));
    fields.model("Event", &json!({"id": "e", "time": T, "kind": "stopped", "data": {"duration_s": 2.5}}));
    fields.model("YardObject", &json!({"id": "o", "speed_mps": 1.5}));
    let streams = json!([{"stream": "s", "reason": "nothing shared"}]);
    fields.model("Alignment", &json!({"place": "p", "state": "partial", "streams": streams}));
    let header = json!({
        "schema": "om3-record-1", "unit": {"id": "u", "name": "Unit"}, "boot": "b", "time": "2026-12-03T07:00:00.000Z",
        "from": "2026-12-03T05:00:00.000Z", "to": "2026-12-03T06:00:00.000Z", "place": "p", "kinds": ["visit", "event"],
        "places": [{"id": "p"}], "streams": [{"id": "s"}], "alignments": [{"place": "p", "state": "single"}],
        "recorded_from": "the live stream", "notes": "a test",
    });
    fields.model("RecordingHeader", &header);
    let index = load("api/INDEX.json");
    let mut replies = 0;
    for reply in items(&index["replies"]) {
        let text = |key: &str| reply[key].as_str().unwrap();
        let model = READ_AS.iter().find(|(operation, _)| *operation == text("operation"));
        let good = reply["status"] == 200 && !text("name").starts_with("error") && text("name") != "visits-odd";
        if let Some((_, model)) = model.filter(|_| good) {
            let sent: Value = serde_json::from_str(&read(fixture("api").join(text("file")))).unwrap();
            let list = sent["items"].as_array().cloned();
            list.unwrap_or_else(|| vec![sent]).iter().for_each(|sent| fields.model(model, sent));
            replies += 1;
        }
    }
    assert_eq!(replies, 28);
    let nothing_seen: Vec<_> = fields.all.difference(&fields.seen).collect();
    assert!(nothing_seen.is_empty(), "{nothing_seen:?}");
    let models: BTreeSet<&str> = fields.all.iter().map(|name| name.split('.').next().unwrap()).collect();
    assert_eq!(models, MODELS.iter().copied().collect());
    // another schema is refused where a recording is read, not here
    assert!(read_model("RecordingHeader", &json!({"schema": "another"})).unwrap().1.contains("schema: \"another\""));
}

/// The check above finds what is wrong.
#[test]
fn a_wrong_field_is_found() {
    let says = |text: &str, sent: Value| Fields::default().says(&Reader(text).value(), &sent);
    for (text, sent) in [
        ("5", json!(5.0)),
        ("None", Value::Null),
        ("false", Value::Null),
        ("Some(false)", json!(false)),
        ("Some([1.0, -2.5])", json!([1, -2.5])),
        ("{\"a\": 1}", json!({"a": 1})),
        ("Some(\"a \\\"b\\\", c\")", json!("a \"b\", c")),
        ("Some(DateTime(1000))", json!("1970-01-01T00:00:01.000Z")),
    ] {
        assert!(says(text, sent), "{text}");
    }
    for (text, sent) in [
        ("5", json!(6)),
        ("5", json!(true)),
        ("None", json!(false)),
        ("Some(false)", Value::Null),
        ("true", Value::Null),
        ("[1.0]", json!([1, 2])),
        ("[]", json!({})),
        ("{\"a\": 1}", json!({"b": 1})),
        ("{\"a\": 1}", json!({"a": 1, "b": 1})),
        ("Some(\"a\")", json!("b")),
        ("Some(DateTime(1000))", json!("1970-01-01T00:00:01.001Z")),
    ] {
        assert!(!says(text, sent), "{text}");
    }
}
