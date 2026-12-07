//! A report of every visit as it ends; the last hour's first.
//!
//! `cargo run --example follow -- [place]`

use pdigger_outdoors_sdk::blocking::Yard;
use pdigger_outdoors_sdk::{FollowQuery, Result};

fn main() -> Result<()> {
    let yard = Yard::new(())?;
    let place = std::env::args().nth(1);
    for report in yard.follow(FollowQuery { place, ..FollowQuery::new().kind("all").since("-1h") }) {
        println!("{}", report?.describe());
    }
    Ok(())
}
