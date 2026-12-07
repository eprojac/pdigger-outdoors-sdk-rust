//! What to do when something goes wrong.

use pdigger_outdoors_sdk::blocking::Yard;
use pdigger_outdoors_sdk::{ErrorCode, Result};

fn main() -> Result<()> {
    let yard = Yard::new(())?;
    match yard.now(()) {
        Ok(now) => println!("{}", now.describe()),
        Err(error) => match error.code {
            ErrorCode::WhichPlace => {
                let places: Vec<String> = yard.places()?.into_iter().map(|p| p.id).collect();
                println!("several places: {}", places.join(", "));
            }
            ErrorCode::Transport | ErrorCode::NotReady => println!("the unit does not answer; try again later"),
            _ => return Err(error),
        },
    }
    Ok(())
}
