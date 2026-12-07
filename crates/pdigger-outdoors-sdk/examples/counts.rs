//! How many vehicles came and left in the last two days, hour by hour.

use pdigger_outdoors_sdk::blocking::Yard;
use pdigger_outdoors_sdk::{CountsQuery, Result, VisitsQuery};

fn main() -> Result<()> {
    let yard = Yard::new(())?;
    println!("{}", yard.counts(CountsQuery::new().last("2d"))?.describe());
    println!("{}", yard.visits(VisitsQuery::new().last("2d"))?.summary().describe());
    Ok(())
}
