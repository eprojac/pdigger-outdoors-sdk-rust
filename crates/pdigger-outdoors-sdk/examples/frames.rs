//! What one camera sees, picture by picture: the last minute, then live (advanced mode).
//!
//! `cargo run --example frames -- cam-a`

use pdigger_outdoors_sdk::{FramesQuery, OutdoorsClient, Result};

#[tokio::main]
async fn main() -> Result<()> {
    let unit = OutdoorsClient::new(())?;
    let stream = std::env::args().nth(1).unwrap_or("cam-a".to_owned());
    let mut frames = unit.streams.frames(&stream, FramesQuery::new().since("-1m").every(1.0));
    while let Some(frame) = frames.next().await {
        let frame = frame?;
        let seen = frame.objects.iter().map(|o| format!("{} {}", o.id, o.label.as_deref().unwrap_or("object")));
        println!("{} {}", frame.time, seen.collect::<Vec<_>>().join(", "));
    }
    Ok(())
}
