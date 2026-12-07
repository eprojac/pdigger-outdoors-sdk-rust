//! Do the cameras of every place agree, and how much of each visit did each of them see?

use pdigger_outdoors_sdk::blocking::Yard;
use pdigger_outdoors_sdk::{Result, VisitsQuery};

fn main() -> Result<()> {
    let yard = Yard::new(())?;
    for place in yard.places()? {
        println!("{}", yard.alignment(place.id.as_str())?.describe());
    }
    for report in yard.visits(VisitsQuery::new().last("1h"))? {
        let shares = report.visit.cameras.iter().filter_map(|c| Some((&c.stream, c.share? * 100.0)));
        let shares: Vec<String> = shares.map(|(stream, share)| format!("{stream} {share:.0} %")).collect();
        println!("{} {}", report.id(), shares.join(", "));
    }
    Ok(())
}
