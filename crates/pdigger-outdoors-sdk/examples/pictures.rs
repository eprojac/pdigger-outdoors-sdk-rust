//! A picture of every vehicle of the last hour, as it came.
//!
//! `cargo run --example pictures -- [folder]`

use std::path::Path;

use pdigger_outdoors_sdk::blocking::Yard;
use pdigger_outdoors_sdk::{PictureQuery, Result, VisitsQuery};

fn main() -> Result<()> {
    let folder = std::env::args().nth(1).unwrap_or("pictures".to_owned());
    std::fs::create_dir_all(&folder)?;
    let yard = Yard::new(())?;
    for report in yard.visits(VisitsQuery::new().last("1h"))? {
        match yard.picture(PictureQuery::new().visit(report.id()).when("arrived")) {
            Ok(picture) => {
                picture.save(Path::new(&folder).join(format!("{}.jpg", report.id())))?;
                println!("{}", picture.describe());
            }
            Err(error) => println!("{} {}", report.id(), error.code),
        }
    }
    Ok(())
}
