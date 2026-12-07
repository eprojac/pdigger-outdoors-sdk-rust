//! What a saved file tells.
//!
//! `cargo run --example replay -- yard.ndjson.gz`

use pdigger_outdoors_sdk::{Replay, Result};

fn main() -> Result<()> {
    let replay = Replay::open(std::env::args().nth(1).unwrap_or("yard.ndjson.gz".to_owned()))?;
    println!("{}", replay.describe());
    println!("{}", replay.summary()?.describe());
    for place in replay.places()? {
        println!("{}", replay.now(place.id.as_str())?.describe());
    }
    Ok(())
}
