//! Record the live messages for some seconds (advanced mode).
//!
//! `cargo run --example record -- live.ndjson.gz 60`

use std::time::Duration;

use pdigger_outdoors_sdk::{OutdoorsClient, RecordQuery, Result};

#[tokio::main]
async fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let path = args.next().unwrap_or("live.ndjson.gz".to_owned());
    let seconds = args.next().and_then(|text| text.parse().ok()).unwrap_or(60.0);
    let unit = OutdoorsClient::new(())?;
    let saved = unit.record(path, RecordQuery::new().seconds(Duration::from_secs_f64(seconds))).await?;
    println!("{}", saved.describe());
    Ok(())
}
