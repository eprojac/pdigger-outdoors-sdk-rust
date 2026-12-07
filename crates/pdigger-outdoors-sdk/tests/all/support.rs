//! Where the fixtures are, units to ask, and small helpers.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use log::{Level, LevelFilter, Log, Metadata, Record};
use pdigger_outdoors_sdk::testing::{FakeBuilder, FakeUnit};
use pdigger_outdoors_sdk::transport::Headers;
use pdigger_outdoors_sdk::{ErrorCode, Kinds, OutdoorsClient, OutdoorsError, Recording, When, Yard, read_recording};
use serde_json::Value;

pub const VISIT: &str = "weighbridge-V000017";

/// The folder of the repository.
pub fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// A file of the fixtures.
pub fn fixture(name: &str) -> PathBuf {
    root().join("fixtures").join(name)
}

/// The text of a file.
pub fn read(path: impl AsRef<Path>) -> String {
    let path = path.as_ref();
    std::fs::read_to_string(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

/// A JSON file of the fixtures.
pub fn load(name: &str) -> Value {
    serde_json::from_str(&read(fixture(name))).unwrap()
}

/// The items of a JSON array.
pub fn items(value: &Value) -> &[Value] {
    value.as_array().unwrap()
}

/// The synthetic recording of a yard.
pub fn yard_file() -> PathBuf {
    fixture("recordings/yard-synthetic.ndjson")
}

pub fn yard_recording() -> Recording {
    read_recording(yard_file()).unwrap()
}

/// The frames of cam-a.
pub fn frames() -> Vec<Value> {
    read(fixture("frames/cam-a.ndjson")).lines().map(|line| serde_json::from_str(line).unwrap()).collect()
}

/// A fake unit that is to know the synthetic recording of a yard.
pub fn yard_builder() -> FakeBuilder {
    FakeUnit::builder().recording(yard_recording())
}

/// A fake unit that knows it.
pub fn yard_unit() -> FakeUnit {
    yard_builder().build()
}

/// A fake unit without a place and a stream.
pub fn empty_unit(header: &str) -> FakeUnit {
    FakeUnit::of(Recording::of_lines([header]).unwrap())
}

/// A yard on a fake unit.
pub fn yard_of(fake: &FakeUnit) -> Yard {
    Yard::new(fake.options()).unwrap()
}

/// A client on a fake unit.
pub fn client_of(fake: &FakeUnit) -> OutdoorsClient {
    OutdoorsClient::new(fake.options()).unwrap()
}

/// The error of a call that must fail.
pub fn error<T>(result: Result<T, OutdoorsError>) -> OutdoorsError {
    result.err().expect("an error")
}

/// The code and the field of the error of a call that must fail.
pub fn refused<T>(result: Result<T, OutdoorsError>) -> (ErrorCode, Option<String>) {
    let error = error(result);
    (error.code, error.field)
}

/// What `refused` gives for a parameter.
pub fn invalid(field: &str) -> (ErrorCode, Option<String>) {
    (ErrorCode::InvalidParam, Some(field.to_owned()))
}

/// Headers.
pub fn headers<const N: usize>(headers: [(&str, &str); N]) -> Headers {
    headers.into_iter().collect()
}

/// Whether two JSON values are the same: numbers by value, the order of keys does not matter.
pub fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(a), Value::Number(b)) => a.as_f64() == b.as_f64(),
        (Value::Array(a), Value::Array(b)) => a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same(a, b)),
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len() && a.iter().all(|(key, a)| b.get(key).is_some_and(|b| same(a, b)))
        }
        _ => a == b,
    }
}

/// Checks that two JSON values are the same.
#[track_caller]
pub fn assert_same(got: &Value, wanted: &Value, what: &str) {
    assert!(same(got, wanted), "{what}\n   got: {got}\nwanted: {wanted}");
}

/// A folder of its own for a test, removed at its end.
pub struct Folder(PathBuf);

impl Folder {
    pub fn new() -> Self {
        static MADE: AtomicUsize = AtomicUsize::new(0);
        let name = format!("outdoors-{}-{}", std::process::id(), MADE.fetch_add(1, Ordering::Relaxed));
        let path = std::env::temp_dir().join(name);
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    pub fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    /// What is in it, by name.
    pub fn names(&self) -> Vec<String> {
        let entries = std::fs::read_dir(&self.0).unwrap();
        let mut names: Vec<String> = entries.map(|entry| entry.unwrap().file_name().into_string().unwrap()).collect();
        names.sort();
        names
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// What the SDK logs in this thread, for as long as this lives.
pub struct Logged;

thread_local! {
    static LINES: RefCell<Option<Vec<(Level, String)>>> = const { RefCell::new(None) };
}

struct Logger;

impl Log for Logger {
    fn enabled(&self, _: &Metadata<'_>) -> bool {
        true
    }

    fn log(&self, record: &Record<'_>) {
        let line = (record.level(), record.args().to_string());
        LINES.with_borrow_mut(|lines| lines.iter_mut().for_each(|lines| lines.push(line.clone())));
    }

    fn flush(&self) {}
}

impl Logged {
    pub fn new() -> Self {
        let _ = log::set_logger(&Logger);
        log::set_max_level(LevelFilter::Debug);
        LINES.set(Some(Vec::new()));
        Self
    }

    /// The lines of this level.
    pub fn lines(&self, level: Level) -> Vec<String> {
        LINES.with_borrow(|lines| {
            lines.iter().flatten().filter(|(of, _)| *of == level).map(|(_, line)| line.clone()).collect()
        })
    }
}

impl Drop for Logged {
    fn drop(&mut self) {
        LINES.set(None);
    }
}

/// The arguments of a vector.
pub struct Args<'a>(pub &'a Value);

impl Args<'_> {
    pub fn text(&self, key: &str) -> Option<String> {
        self.0[key].as_str().map(str::to_owned)
    }

    pub fn number(&self, key: &str) -> Option<f64> {
        self.0[key].as_f64()
    }

    pub fn whole(&self, key: &str) -> Option<usize> {
        self.0[key].as_u64().map(|n| n as usize)
    }

    pub fn flag(&self, key: &str) -> Option<bool> {
        self.0[key].as_bool()
    }

    pub fn when(&self, key: &str) -> Option<When> {
        self.text(key).map(When::from)
    }

    /// A list, or one text with commas.
    pub fn kinds(&self, key: &str) -> Option<Kinds> {
        match &self.0[key] {
            Value::String(text) => Some(text.split(',').map(str::to_owned).collect::<Vec<_>>().into()),
            Value::Array(kinds) => {
                Some(kinds.iter().map(|k| k.as_str().unwrap().to_owned()).collect::<Vec<_>>().into())
            }
            _ => None,
        }
    }
}
