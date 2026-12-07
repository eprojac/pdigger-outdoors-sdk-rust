//! Everything the unit tells of as it happens, but the pictures of every second (advanced mode).

use pdigger_outdoors_sdk::{LiveQuery, OutdoorsClient, Result};

#[tokio::main]
async fn main() -> Result<()> {
    let unit = OutdoorsClient::new(())?;
    let mut messages = unit.live(LiveQuery::new().kinds(["visit", "event", "alignment", "stream"]));
    while let Some(message) = messages.next().await {
        println!("{}", message?.describe());
    }
    Ok(())
}
