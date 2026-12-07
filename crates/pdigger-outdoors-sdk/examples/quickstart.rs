//! What is in the yard now, and what came in the last two hours.

use pdigger_outdoors_sdk::blocking::Yard;
use pdigger_outdoors_sdk::{Result, VisitsQuery};

fn main() -> Result<()> {
    let yard = Yard::new(())?;
    for place in yard.places()? {
        println!("{}", yard.now(place.id.as_str())?.describe());
    }
    println!("{}", yard.visits(VisitsQuery::new().last("2h"))?.describe());
    Ok(())
}
