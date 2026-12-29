//! Compiles the lists an app bundles into the stand-in engine beside them (`files::write_stand_in`), so a new profile's
//! first page is blocked on before its own lists have compiled. Run by the app's build (scripts/gpui/build-app.sh):
//!
//! cargo run -p bay-lists --example stand-in-engine -- <FilterLists folder> <filter_lists.json>

use std::error::Error;
use std::path::PathBuf;

use bay_lists::{Catalogue, ListSource, files};

fn main() -> Result<(), Box<dyn Error>> {
    let mut arguments = std::env::args_os().skip(1).map(PathBuf::from);
    let (Some(bundled), Some(catalogue)) = (arguments.next(), arguments.next()) else {
        return Err("usage: stand-in-engine <FilterLists folder> <filter_lists.json>".into());
    };
    let lists: Vec<ListSource> = Catalogue::parse(&std::fs::read_to_string(catalogue)?)
        .lists
        .into_iter()
        // Include malware and phishing rules while a fresh profile builds its own engine.
        .filter(|list| list.default_on && list.lang.is_none())
        .map(|list| ListSource {
            id: list.id,
            hosts: list.hosts,
        })
        .collect();
    let ids = files::write_stand_in(&bundled, &lists)?;
    println!("stand-in engine: {} lists", ids.len());
    Ok(())
}
