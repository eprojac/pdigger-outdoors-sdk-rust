//! What is at a place, as it changes.
//!
//! `cargo run --example watch -- weighbridge`

use pdigger_outdoors_sdk::Result;
use pdigger_outdoors_sdk::blocking::Yard;

fn main() -> Result<()> {
    let yard = Yard::new(())?;
    let place = std::env::args().nth(1).unwrap_or("weighbridge".to_owned());
    let mut shown = String::new();
    for now in yard.watch(place.as_str()) {
        let text = now?.describe();
        let objects: String = text.lines().skip(1).collect();
        if objects != shown {
            shown = objects;
            println!("{text}");
        }
    }
    Ok(())
}
