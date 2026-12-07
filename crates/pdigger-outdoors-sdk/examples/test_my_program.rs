//! How to test your own program without a unit: `cargo test --example test_my_program`.

use pdigger_outdoors_sdk::blocking::Yard;
use pdigger_outdoors_sdk::{Result, VisitsQuery};

/// The program to test.
fn trucks_that_left_loaded(yard: &Yard) -> Result<Vec<String>> {
    let trucks = yard.visits(VisitsQuery::new().last("2h").type_("semi_trailer"))?;
    let loaded = trucks.iter().filter(|report| report.load_left().is_some_and(|load| load != "empty"));
    Ok(loaded.map(|report| report.id().to_owned()).collect())
}

fn main() -> Result<()> {
    println!("{}", trucks_that_left_loaded(&Yard::new(())?)?.join(", "));
    Ok(())
}

#[cfg(test)]
mod tests {
    use pdigger_outdoors_sdk::testing::{Failure, FakeUnit, json, make_visit};

    use super::*;

    #[test]
    fn only_those_that_left_loaded() -> Result<()> {
        let fake = FakeUnit::new();
        let load = json!({"state": "loaded", "band": [75, 100]});
        let left = json!({"time": "2026-12-03T05:34:02.000Z", "seen": true, "load": load});
        fake.close_visit(make_visit(json!({"id": "weighbridge-V000001", "left": left})));
        fake.close_visit(make_visit(json!({"id": "weighbridge-V000002"})));
        fake.fail("listVisits", Failure::new().retry_ms(500)); // the unit is starting: the SDK tries again
        let yard = Yard::new(fake.options())?;
        assert_eq!(trucks_that_left_loaded(&yard)?, ["weighbridge-V000001"]);
        assert_eq!(fake.slept().len(), 1); // it waited once (and the test did not have to)
        Ok(())
    }
}
