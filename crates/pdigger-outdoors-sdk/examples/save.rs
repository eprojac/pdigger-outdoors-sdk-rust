//! Save a day to a file, and read it again without the unit.
//!
//! `cargo run --example save -- 2026-11-06 day.ndjson.gz`

use pdigger_outdoors_sdk::blocking::Yard;
use pdigger_outdoors_sdk::{Replay, Result, SaveQuery};

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let day = args.next().unwrap_or("2026-11-06".to_owned());
    let path = args.next().unwrap_or("day.ndjson.gz".to_owned());
    println!("{}", Yard::new(())?.save(&path, SaveQuery::new().day(day))?.describe());
    println!("{}", Replay::open(&path)?.summary()?.describe());
    Ok(())
}
