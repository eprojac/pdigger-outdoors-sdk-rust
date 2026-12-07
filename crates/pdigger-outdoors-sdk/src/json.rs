//! Reading JSON leniently: what the SDK does not need may be missing, null or of another type (SDK-DESIGN.md, 3.1).
//!
//! A field of the wrong type reads as if it were not there. Only the few fields a model cannot do without are required
//! (`Reader::need_*`): without one of them the whole object does not decode. Every model keeps the object it was read
//! from, so unknown fields are never lost. Nested models share it: a clone of [`Json`] copies no text.

use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::sync::Arc;

use serde::de::{Deserialize, Deserializer, MapAccess, SeqAccess, Visitor};
use serde::ser::{Serialize, Serializer};
use serde_json::{Number, Value};

use crate::error::{OutdoorsError, Result};
use crate::times::DateTime;

/// The largest whole number every language reads exactly.
const MAX_INT: u64 = (1 << 53) - 1;
/// Larger numbers are no quantity of a yard: they read as missing.
const MAX_NUM: f64 = 1e12;

/// A JSON value, cheap to clone, with the keys of objects in the order they were sent.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Json {
    Null,
    Flag(bool),
    Number(Number),
    Text(Arc<str>),
    List(Arc<[Json]>),
    Object(Object),
}

/// A JSON object. Of a key that comes twice the last value counts.
#[derive(Clone, Default)]
pub(crate) struct Object(Arc<[(String, Json)]>);

impl Object {
    pub(crate) fn get(&self, key: &str) -> Option<&Json> {
        self.0.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = (&str, &Json)> {
        self.0.iter().map(|(k, v)| (k.as_str(), v))
    }

    /// The same object with these fields, in the place of those it has.
    pub(crate) fn with<const N: usize>(&self, fields: [(&str, Json); N]) -> Object {
        let mut all: Vec<(String, Json)> = self.0.to_vec();
        for (key, value) in fields {
            match all.iter_mut().find(|(k, _)| k == key) {
                Some(field) => field.1 = value,
                None => all.push((key.to_owned(), value)),
            }
        }
        Object(all.into())
    }

    /// The same object without a field.
    #[cfg(feature = "testing")]
    pub(crate) fn without(&self, key: &str) -> Object {
        Object(self.0.iter().filter(|(k, _)| k != key).cloned().collect())
    }

    pub(crate) fn to_value(&self) -> Value {
        Value::Object(self.iter().map(|(k, v)| (k.to_owned(), v.to_value())).collect())
    }
}

/// An object of these fields.
pub(crate) fn object<const N: usize>(fields: [(&str, Json); N]) -> Object {
    Object::default().with(fields)
}

impl fmt::Debug for Object {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_map().entries(self.iter()).finish()
    }
}

impl PartialEq for Object {
    fn eq(&self, other: &Self) -> bool {
        self.to_value() == other.to_value()
    }
}

impl Json {
    pub(crate) fn object(&self) -> Option<&Object> {
        match self {
            Json::Object(object) => Some(object),
            _ => None,
        }
    }

    pub(crate) fn text(&self) -> Option<&str> {
        match self {
            Json::Text(text) => Some(text),
            _ => None,
        }
    }

    pub(crate) fn items(&self) -> &[Json] {
        match self {
            Json::List(items) => items,
            _ => &[],
        }
    }

    /// A JSON number, whatever its size.
    pub(crate) fn number(&self) -> Option<f64> {
        match self {
            Json::Number(number) => number.as_f64(),
            _ => None,
        }
    }

    /// A number of at most 1e12 in size (a boolean is no number).
    pub(crate) fn num(&self) -> Option<f64> {
        self.number().filter(|x| x.abs() <= MAX_NUM)
    }

    /// A whole number (`5` or `5.0`) of at most 2^53 - 1 in size.
    pub(crate) fn whole(&self) -> Option<i64> {
        let Json::Number(number) = self else { return None };
        let whole = match number.as_i64() {
            Some(whole) => whole,
            None => number.as_f64().filter(|x| x.fract() == 0.0)? as i64,
        };
        (whole.unsigned_abs() <= MAX_INT).then_some(whole)
    }

    pub(crate) fn flag(&self) -> Option<bool> {
        match self {
            Json::Flag(flag) => Some(*flag),
            _ => None,
        }
    }

    pub(crate) fn to_value(&self) -> Value {
        match self {
            Json::Null => Value::Null,
            Json::Flag(flag) => Value::Bool(*flag),
            Json::Number(number) => Value::Number(number.clone()),
            Json::Text(text) => Value::String(text.as_ref().to_owned()),
            Json::List(items) => Value::Array(items.iter().map(Json::to_value).collect()),
            Json::Object(object) => object.to_value(),
        }
    }

    /// The value as one line of JSON.
    pub(crate) fn to_line(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }
}

impl From<&Value> for Json {
    fn from(value: &Value) -> Self {
        match value {
            Value::Null => Json::Null,
            Value::Bool(flag) => Json::Flag(*flag),
            Value::Number(number) => Json::Number(number.clone()),
            Value::String(text) => Json::from(text.as_str()),
            Value::Array(items) => Json::List(items.iter().map(Json::from).collect()),
            Value::Object(fields) => Json::Object(Object(fields.iter().map(|(k, v)| (k.clone(), v.into())).collect())),
        }
    }
}

impl From<&str> for Json {
    fn from(text: &str) -> Self {
        Json::Text(text.into())
    }
}

impl<T: Into<Json>> From<Option<T>> for Json {
    fn from(value: Option<T>) -> Self {
        value.map_or(Json::Null, Into::into)
    }
}

impl From<String> for Json {
    fn from(text: String) -> Self {
        Json::from(text.as_str())
    }
}

impl From<&String> for Json {
    fn from(text: &String) -> Self {
        Json::from(text.as_str())
    }
}

impl From<bool> for Json {
    fn from(flag: bool) -> Self {
        Json::Flag(flag)
    }
}

impl From<i64> for Json {
    fn from(number: i64) -> Self {
        Json::Number(number.into())
    }
}

impl From<f64> for Json {
    fn from(number: f64) -> Self {
        Number::from_f64(number).map_or(Json::Null, Json::Number)
    }
}

impl From<DateTime> for Json {
    fn from(t: DateTime) -> Self {
        Json::from(t.to_string())
    }
}

impl From<BTreeMap<String, i64>> for Json {
    fn from(counts: BTreeMap<String, i64>) -> Self {
        Json::Object(Object(counts.into_iter().map(|(key, n)| (key, n.into())).collect()))
    }
}

impl From<Object> for Json {
    fn from(object: Object) -> Self {
        Json::Object(object)
    }
}

impl<T: Into<Json>> From<Vec<T>> for Json {
    fn from(items: Vec<T>) -> Self {
        Json::List(items.into_iter().map(Into::into).collect())
    }
}

impl Serialize for Json {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        match self {
            Json::Null => serializer.serialize_unit(),
            Json::Flag(flag) => serializer.serialize_bool(*flag),
            Json::Number(number) => number.serialize(serializer),
            Json::Text(text) => serializer.serialize_str(text),
            Json::List(items) => serializer.collect_seq(items.iter()),
            Json::Object(object) => object.serialize(serializer),
        }
    }
}

impl Serialize for Object {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        serializer.collect_map(self.iter())
    }
}

impl<'de> Deserialize<'de> for Json {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        deserializer.deserialize_any(JsonVisitor)
    }
}

struct JsonVisitor;

impl<'de> Visitor<'de> for JsonVisitor {
    type Value = Json;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("JSON")
    }

    fn visit_unit<E>(self) -> std::result::Result<Json, E> {
        Ok(Json::Null)
    }

    fn visit_bool<E>(self, flag: bool) -> std::result::Result<Json, E> {
        Ok(Json::Flag(flag))
    }

    fn visit_i64<E>(self, number: i64) -> std::result::Result<Json, E> {
        Ok(Json::Number(number.into()))
    }

    fn visit_u64<E>(self, number: u64) -> std::result::Result<Json, E> {
        Ok(Json::Number(number.into()))
    }

    fn visit_f64<E>(self, number: f64) -> std::result::Result<Json, E> {
        Ok(number.into())
    }

    fn visit_str<E>(self, text: &str) -> std::result::Result<Json, E> {
        Ok(text.into())
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<Json, A::Error> {
        let mut items = Vec::new();
        while let Some(item) = seq.next_element()? {
            items.push(item);
        }
        Ok(Json::List(items.into()))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> std::result::Result<Json, A::Error> {
        let mut fields: Vec<(String, Json)> = Vec::new();
        while let Some(field) = map.next_entry()? {
            fields.push(field);
        }
        let keys: HashSet<&str> = fields.iter().map(|(key, _)| key.as_str()).collect();
        if keys.len() < fields.len() {
            let last_ones: BTreeMap<String, Json> = fields.into_iter().collect();
            return Ok(Json::Object(Object(last_ones.into_iter().collect())));
        }
        Ok(Json::Object(Object(fields.into())))
    }
}

/// JSON nested deeper than this (arrays and objects inside each other) is not read, in every language alike.
pub(crate) const MAX_DEPTH: i64 = 100;

/// The JSON value of a text, or why it is none.
pub(crate) fn parse(text: &str) -> std::result::Result<Json, String> {
    let opened = text.bytes().filter(|b| matches!(b, b'[' | b'{')).count();
    if opened as i64 > MAX_DEPTH && depth(text) > MAX_DEPTH {
        return Err("JSON nested too deep".to_owned());
    }
    serde_json::from_str(text).or_else(|error| serde_json::from_str(&mended(text)).map_err(|_| error.to_string()))
}

/// How deep arrays and objects lie inside each other in a JSON text (what is inside its strings does not count).
fn depth(text: &str) -> i64 {
    let (mut deepest, mut level, mut inside, mut escaped) = (0, 0, false, false);
    for byte in text.bytes() {
        match byte {
            _ if inside && escaped => escaped = false,
            b'\\' if inside => escaped = true,
            b'"' => inside = !inside,
            _ if inside => {}
            b'[' | b'{' => {
                level += 1;
                deepest = deepest.max(level);
            }
            b']' | b'}' => level -= 1,
            _ => {}
        }
    }
    deepest
}

/// The JSON value of the bytes of a reply.
pub(crate) fn parse_bytes(bytes: &[u8]) -> std::result::Result<Json, String> {
    let text = std::str::from_utf8(bytes).map_err(|error| error.to_string())?;
    parse(text.strip_prefix('\u{feff}').unwrap_or(text))
}

/// What JSON allows and serde_json refuses, written in another way: a number that no double holds is `null` (it would read
/// as missing), half of a surrogate pair is U+FFFD.
fn mended(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let (mut at, mut copied, mut inside) = (0, 0, false);
    while at < bytes.len() {
        let start = at;
        let instead = match bytes[at] {
            b'"' => {
                inside = !inside;
                at += 1;
                None
            }
            b'\\' if inside => match (surrogate(bytes, at), surrogate(bytes, at + 6)) {
                (Some(0xd800..0xdc00), Some(0xdc00..)) => {
                    at += 12;
                    None
                }
                (Some(_), _) => {
                    at += 6;
                    Some("\\ufffd")
                }
                _ => {
                    at += 2;
                    None
                }
            },
            b'-' | b'0'..=b'9' if !inside => {
                let part = |c: &&u8| matches!(c, b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9');
                at += bytes[at..].iter().take_while(part).count();
                too_large(&text[start..at]).then_some("null")
            }
            _ => {
                at += 1;
                None
            }
        };
        if let Some(instead) = instead {
            out.push_str(&text[copied..start]);
            out.push_str(instead);
            copied = at;
        }
    }
    out.push_str(&text[copied..]);
    out
}

/// The surrogate of an escape `\uD800` to `\uDFFF` that begins here.
fn surrogate(bytes: &[u8], at: usize) -> Option<u16> {
    let digits = bytes.get(at..at + 6)?.strip_prefix(b"\\u")?;
    let code = u16::from_str_radix(std::str::from_utf8(digits).ok()?, 16).ok()?;
    (0xd800..0xe000).contains(&code).then_some(code)
}

/// Whether this is a JSON number that no double holds.
fn too_large(number: &str) -> bool {
    serde_json::from_str::<f64>(number).is_err_and(|error| error.to_string().starts_with("number out of range"))
}

/// A text without the blanks at both ends (Unicode's, and the four separators before the space).
pub(crate) fn strip(text: &str) -> &str {
    text.trim_matches(|c: char| c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c))
}

/// Reads the fields of one JSON object.
pub(crate) struct Reader {
    pub(crate) o: Object,
    what: &'static str,
}

impl Reader {
    pub(crate) fn new(data: &Json, what: &'static str) -> Result<Self> {
        let o = data.object().ok_or_else(|| OutdoorsError::decode(format!("{what}: not a JSON object")))?;
        Ok(Self { o: o.clone(), what })
    }

    /// The nested object, or an empty one.
    pub(crate) fn sub(&self, key: &str) -> Self {
        Self { o: self.obj(key).unwrap_or_default(), what: self.what }
    }

    pub(crate) fn text(&self, key: &str) -> Option<String> {
        self.o.get(key)?.text().map(str::to_owned)
    }

    pub(crate) fn num(&self, key: &str) -> Option<f64> {
        self.o.get(key)?.num()
    }

    pub(crate) fn whole(&self, key: &str) -> Option<i64> {
        self.o.get(key)?.whole()
    }

    pub(crate) fn flag(&self, key: &str) -> Option<bool> {
        self.o.get(key)?.flag()
    }

    pub(crate) fn time(&self, key: &str) -> Option<DateTime> {
        DateTime::parse(self.o.get(key)?.text()?)
    }

    /// The array, or an empty one.
    pub(crate) fn items(&self, key: &str) -> &[Json] {
        self.o.get(key).map_or(&[], Json::items)
    }

    /// The strings of an array (anything else in it is left out).
    pub(crate) fn texts(&self, key: &str) -> Vec<String> {
        self.items(key).iter().filter_map(Json::text).map(str::to_owned).collect()
    }

    /// An array of exactly `N` numbers.
    pub(crate) fn nums<const N: usize>(&self, key: &str) -> Option<[f64; N]> {
        numbers(self.items(key))
    }

    pub(crate) fn obj(&self, key: &str) -> Option<Object> {
        self.o.get(key)?.object().cloned()
    }

    pub(crate) fn need_text(&self, key: &str) -> Result<String> {
        self.text(key).ok_or_else(|| OutdoorsError::decode(format!("{}: no '{key}'", self.what)))
    }

    pub(crate) fn need_time(&self, key: &str) -> Result<DateTime> {
        self.time(key).ok_or_else(|| OutdoorsError::decode(format!("{}: no time '{key}'", self.what)))
    }

    pub(crate) fn need_whole(&self, key: &str) -> Result<i64> {
        self.whole(key).ok_or_else(|| OutdoorsError::decode(format!("{}: no whole number '{key}'", self.what)))
    }

    /// A nested object; none when it is missing, an error when it does not decode.
    pub(crate) fn one<T>(&self, key: &str, read: impl FnOnce(&Json) -> Result<T>) -> Result<Option<T>> {
        self.o.get(key).filter(|value| value.object().is_some()).map(read).transpose()
    }

    /// The objects of an array; those that do not decode are left out.
    pub(crate) fn many<T>(&self, key: &str, read: impl Fn(&Json) -> Result<T>) -> Vec<T> {
        self.items(key).iter().filter_map(|value| read(value).ok()).collect()
    }
}

/// Exactly `N` numbers.
pub(crate) fn numbers<const N: usize>(items: &[Json]) -> Option<[f64; N]> {
    let all: Option<Vec<f64>> = items.iter().map(Json::num).collect();
    all?.try_into().ok()
}

#[cfg(test)]
mod tests {
    use serde::de::value::{BytesDeserializer, Error};
    use serde_json::json;

    use super::*;

    fn read(text: &str) -> Value {
        parse(text).unwrap().to_value()
    }

    #[test]
    fn what_serde_json_refuses() {
        assert_eq!(read("1e400"), json!(null));
        assert_eq!(read("[-1E999, 1, {\"a\": 1e+400}]"), json!([null, 1, {"a": null}]));
        assert_eq!(read(r#""\ud800""#), json!("\u{fffd}"));
        assert_eq!(
            read(r#""a\uDC00 \ud83d\uDE00 b\ud83dc\ud800\u0041""#),
            json!("a\u{fffd} \u{1f600} b\u{fffd}c\u{fffd}A")
        );
        assert_eq!(
            read(r#"{"\ud800 1e400 \\ud800 \"": [1e400, "1e400"]}"#),
            json!({"\u{fffd} 1e400 \\ud800 \"": [null, "1e400"]})
        );
        assert_eq!(read(r#"["\ud80"#.replace("[\"\\ud80", "[1e400]").as_str()), json!([null]));
        assert_eq!(read(r#"["\ud83d\ude00", 1e400, "\ud800", 1e400]"#), json!(["\u{1f600}", null, "\u{fffd}", null]));
    }

    #[test]
    fn what_is_no_json() {
        for text in
            ["", "{", "[1e400", "nul", "NaN", "-Infinity", "[1,]", "01", "1 2", "\"\\ud800", "\"\\ud8", "\u{feff}1"]
        {
            assert!(parse(text).is_err(), "{text}");
        }
        assert_eq!(parse(&"[".repeat(200_000)).unwrap_err(), "JSON nested too deep");
        let deep = |n: usize| format!("{}{}", "[".repeat(n), "]".repeat(n));
        assert!(parse(&deep(100)).is_ok());
        assert_eq!(parse(&deep(101)).unwrap_err(), "JSON nested too deep");
        assert!(parse(&format!(r#"["{}\\"]"#, "[".repeat(200))).is_ok());
        assert!(parse_bytes(b"\"\xff\"").unwrap_err().contains("utf-8"));
        assert_eq!(parse_bytes("\u{feff}[1]".as_bytes()).unwrap().items().len(), 1);
        let bytes = BytesDeserializer::<Error>::new(b"x");
        assert_eq!(Json::deserialize(bytes).unwrap_err().to_string(), "invalid type: byte array, expected JSON");
    }

    #[test]
    fn objects() {
        let object = parse(r#"{"b": 1, "a": 2, "b": 3}"#).unwrap();
        assert_eq!(object.to_value(), json!({"a": 2, "b": 3}));
        assert_eq!(format!("{object:?}"), r#"Object({"a": Number(Number(2)), "b": Number(Number(3))})"#);
        assert_eq!(object, parse(r#"{"b": 3, "a": 2}"#).unwrap());
        assert_eq!(
            parse(r#"{"b": 1, "a": [true, null, "x", -1, 0.5]}"#).unwrap().to_line(),
            r#"{"b":1,"a":[true,null,"x",-1,0.5]}"#
        );
    }

    #[test]
    fn values() {
        let facts = [("i", 5.into()), ("f", 0.5.into()), ("n", f64::NAN.into()), ("t", "x".into()), ("b", true.into())];
        let value = json!({"i": 5, "f": 0.5, "n": null, "t": "x", "b": true});
        assert_eq!(object(facts).to_value(), value);
        assert_eq!(Json::from(&json!([value])).to_value(), json!([value]));
        let name = "x".to_owned();
        assert_eq!(
            Json::from(vec![Json::from(&name), name.into(), None::<&str>.into()]).to_value(),
            json!(["x", "x", null])
        );
        assert_eq!(Json::from(BTreeMap::from([("a".to_owned(), 1)])).to_value(), json!({"a": 1}));
        assert_eq!(Json::from(DateTime::from_ms(0)).to_value(), json!("1970-01-01T00:00:00.000Z"));
    }

    #[test]
    fn numbers_of_the_wrong_kind_are_missing() {
        let whole = |text: &str| parse(text).unwrap().whole();
        assert_eq!(
            [whole("5"), whole("5.0"), whole("-5"), whole("5.5"), whole("true")],
            [Some(5), Some(5), Some(-5), None, None]
        );
        assert_eq!(
            [whole("9007199254740991"), whole("-9007199254740991.0")],
            [Some((1 << 53) - 1), Some(1 - (1 << 53))]
        );
        assert_eq!([whole("9007199254740992"), whole("-9007199254740992")], [None, None]);
        assert_eq!([whole("18446744073709551615"), whole("1e300"), whole("\"5\"")], [None, None, None]);
        let num = |text: &str| parse(text).unwrap().num();
        assert_eq!([num("5"), num("-1e12"), num("1.1e12"), num("false")], [Some(5.0), Some(-1e12), None, None]);
    }

    #[test]
    fn blanks() {
        assert_eq!(strip(" \t\u{1c}\u{a0}a b\u{2003}\r\n\u{1f}"), "a b");
    }
}
