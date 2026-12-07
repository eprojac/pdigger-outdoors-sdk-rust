//! Wait until a vehicle stands on the scale (advanced mode).
//!
//! Its `zones` are the zones its middle is in. Its visit tells whether all of it is on the scale (`whole`).

use std::time::Duration;

use pdigger_outdoors_sdk::{Message, OutdoorsClient, Result, WaitQuery, What, YardObject};

fn stands_on_the_scale(object: &YardObject) -> bool {
    let standing = object.state.as_deref() == Some("standing");
    object.kind.as_deref() == Some("vehicle") && standing && object.zones.iter().any(|zone| zone == "scale")
}

fn fits(message: &Message) -> bool {
    matches!(message, Message::Now(m) if m.now.objects.iter().any(stands_on_the_scale))
}

#[tokio::main]
async fn main() -> Result<()> {
    let unit = OutdoorsClient::new(())?;
    let ask = WaitQuery::new().kinds("now").timeout(Duration::from_secs(3600));
    if let Message::Now(m) = unit.wait_for(What::fits(fits), ask).await? {
        println!("{}", m.now.describe());
    }
    Ok(())
}
