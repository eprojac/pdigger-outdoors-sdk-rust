//! What a recording says, file by file (SDK-DESIGN.md, 9.1): for the golden tests, and for `examples/parity.rs`.

use std::path::Path;
use std::sync::Arc;

use pdigger_outdoors_sdk::{
    CountsQuery, DateTime, FollowQuery, Message, Replay, Result, VisitReport, VisitsQuery, serde_json,
};
use serde_json::{Map, Value, json};

/// At how many moments, evenly spread over the recording, `now.txt` looks.
const MOMENTS: i64 = 11;
const KINDS: [&str; 3] = ["vehicle", "person", "all"];

/// A golden file: text, or data.
pub enum Golden {
    Text(String),
    Data(Value),
}

/// The golden files of a recording, by name.
pub fn goldens(recording: &Path) -> Result<Vec<(&'static str, Golden)>> {
    let replay = Replay::open(recording)?;
    let all = replay.visits(VisitsQuery::new().kind("all"))?;
    Ok(vec![
        ("yard.txt", Golden::Text(yard(&replay)?)),
        ("messages.txt", Golden::Text(lines(replay.messages().iter().map(Message::describe)))),
        ("versions.txt", Golden::Text(versions(&replay))),
        ("reports.txt", Golden::Text(all.describe() + "\n")),
        ("reports.json", Golden::Data(all.to_value())),
        ("follow.txt", Golden::Text(follow(&replay)?)),
        ("events.txt", Golden::Text(replay.events(())?.describe() + "\n")),
        ("now.txt", Golden::Text(now(&replay)?)),
        ("counts.txt", Golden::Text(counts(&replay)?.0)),
        ("counts.json", Golden::Data(counts(&replay)?.1)),
        ("alignment.txt", Golden::Text(alignment(&replay)?)),
        ("summary.txt", Golden::Text(summary(&replay)?.0)),
        ("summary.json", Golden::Data(summary(&replay)?.1)),
    ])
}

/// The golden texts of a recording, one after the other, each below a line with its name.
pub fn page(recording: &Path) -> Result<String> {
    let mut page = String::new();
    for (name, golden) in goldens(recording)? {
        if let Golden::Text(text) = golden {
            page += &format!("== {name}\n{text}");
        }
    }
    Ok(page)
}

/// A line for each of these.
fn lines(items: impl IntoIterator<Item = String>) -> String {
    items.into_iter().map(|item| item + "\n").collect()
}

fn or(text: String, nothing: &str) -> String {
    if text.is_empty() { format!("{nothing}\n") } else { text }
}

fn yard(replay: &Replay) -> Result<String> {
    let (places, streams) = (replay.places()?.describe(), replay.streams()?.describe());
    Ok(lines([replay.describe(), places, streams, format!("skipped lines: {}", replay.skipped())]))
}

/// The report of every version of every visit: open and merged ones too.
fn versions(replay: &Replay) -> String {
    let names = Arc::new(replay.header().map(|header| header.names()).unwrap_or_default());
    let report = |message: &Message| match message {
        Message::Visit(m) => Some(VisitReport::new(Arc::clone(&m.visit), Arc::clone(&names)).describe()),
        _ => None,
    };
    lines(replay.messages().iter().filter_map(report))
}

fn follow(replay: &Replay) -> Result<String> {
    let reports: Result<Vec<VisitReport>> = replay.follow(FollowQuery::new().kind("all")).collect();
    Ok(or(lines(reports?.iter().map(VisitReport::describe)), "no visits"))
}

/// What was at every place at moments spread over the recording, and every recorded `now` message.
fn now(replay: &Replay) -> Result<String> {
    let mut said = Vec::new();
    for place in replay.places()? {
        match replay.bounds(Some(&place.id)) {
            Err(error) => said.push(format!("{}: {}", place.id, error.code)),
            Ok((first, newest)) => {
                for i in 0..MOMENTS {
                    let t = first.ms() + (newest.ms() - first.ms()) * i / (MOMENTS - 1);
                    said.push(replay.at(DateTime::from_ms(t), place.id.as_str())?.describe());
                }
            }
        }
    }
    let nows = replay.messages().iter().filter_map(|message| match message {
        Message::Now(m) => Some(m.now.describe()),
        _ => None,
    });
    said.extend(nows);
    Ok(or(lines(said), "no places"))
}

fn counts(replay: &Replay) -> Result<(String, Value)> {
    let (mut said, mut rows) = (Vec::new(), Vec::new());
    let places: Vec<Option<String>> = replay.places()?.into_iter().map(|place| Some(place.id)).collect();
    for place in [None].into_iter().chain(places) {
        for kind in KINDS {
            for bucket in ["hour", "day"] {
                let mut query = CountsQuery::new().kind(kind).bucket(bucket);
                query.place.clone_from(&place);
                match replay.counts(query) {
                    Ok(counts) => {
                        said.push(counts.describe());
                        rows.push(without_empty(counts.to_value()));
                    }
                    Err(error) => {
                        let place = place.as_deref().unwrap_or("all places");
                        said.push(format!("{place}, {kind}, {bucket}: {}", error.code));
                        rows.push(json!({"error": error.code.as_str()}));
                    }
                }
            }
        }
    }
    Ok((lines(said), Value::Array(rows)))
}

/// Counts with only the buckets in which something came or left, and how many buckets there are in all.
fn without_empty(mut counts: Value) -> Value {
    let buckets = counts["buckets"].as_array().cloned().unwrap_or_default();
    let busy = |bucket: &Value| bucket["arrived"] != 0 || bucket["left"] != 0;
    counts["bucket_count"] = buckets.len().into();
    counts["buckets"] = buckets.into_iter().filter(busy).collect();
    counts
}

fn alignment(replay: &Replay) -> Result<String> {
    let mut said = Vec::new();
    for place in replay.places()? {
        match replay.alignment(place.id.as_str()) {
            Ok(alignment) => said.push(alignment.describe()),
            Err(error) => said.push(format!("{}: {}", place.id, error.code)),
        }
    }
    let messages = replay.messages().iter().filter_map(|message| match message {
        Message::Alignment(m) => Some(m.alignment.describe()),
        _ => None,
    });
    said.extend(messages);
    Ok(or(lines(said), "no places"))
}

fn summary(replay: &Replay) -> Result<(String, Value)> {
    let (mut said, mut rows) = (Vec::new(), Map::new());
    for kind in KINDS {
        let summary = replay.visits(VisitsQuery::new().kind(kind))?.summary();
        said.extend([kind.to_owned(), summary.describe()]);
        rows.insert(kind.to_owned(), summary.to_value());
    }
    Ok((lines(said), Value::Object(rows)))
}
