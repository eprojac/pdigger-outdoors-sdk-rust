//! The visits of a day as a table.
//!
//! `cargo run --example history_to_csv -- 2026-11-06 visits.csv`

use pdigger_outdoors_sdk::blocking::Yard;
use pdigger_outdoors_sdk::serde_json::Value;
use pdigger_outdoors_sdk::{Result, VisitsQuery};

const COLUMNS: [&str; 10] =
    ["id", "place", "noun", "start", "end", "duration_s", "load_came", "load_left", "load_change", "complete"];

/// A cell of the table: text in quotes, nothing for null.
fn cell(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(text) => format!("\"{}\"", text.replace('"', "\"\"")),
        other => other.to_string(),
    }
}

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let day = args.next().unwrap_or("2026-11-06".to_owned());
    let path = args.next().unwrap_or("visits.csv".to_owned());
    let visits = Yard::new(())?.visits(VisitsQuery::new().day(day))?;
    let mut table = format!("{}\n", COLUMNS.join(","));
    for report in &visits {
        let row = report.to_value();
        table += &COLUMNS.map(|column| cell(&row[column])).join(",");
        table.push('\n');
    }
    std::fs::write(&path, table)?;
    println!("{} visits in {path}", visits.len());
    Ok(())
}
