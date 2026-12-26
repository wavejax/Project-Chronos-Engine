//! A library the size of the whole catalogue. Slow without optimisation, so it
//! runs separately: `cargo test --release -p m2-bulk --test full_size -- --ignored`.
//! Set `CHRONOS_KEEP` to a new folder to keep the result for the console's own
//! reader (`console-mod/hook-src/tests/read_library.c`).
mod common;
use common::Bench;
use m2_bulk::{check, facts::Facts, plan::Settings};
use std::{fs, time::Instant};

#[test]
#[ignore = "builds several hundred games"]
fn the_whole_catalogue_fits_and_can_be_updated() {
    let bench = Bench::new();
    bench.console_disc();
    let facts = Facts::bundled();
    for (index, game) in facts.games.iter().enumerate() {
        let title: String = game.title.replace([':', '/', '?', '"', '*', '|', '<', '>', '\\'], "-");
        let name = format!("{title} ({}) #{index}", if game.america.is_empty() { "Japan" } else { "USA" });
        if game.kind.is_cd() {
            bench.disc(&format!("CD/{name}/{name}"), index as u32);
        } else {
            bench.card(&format!("Cards/{name}.pce"), index as u32);
        }
    }
    let started = Instant::now();
    let mut rows = bench.draft(&Settings::default());
    assert_eq!(rows.len(), facts.games.len());
    rows.iter_mut().for_each(|row| row.include = true);
    println!("planned {} games in {:.1?}", rows.len(), started.elapsed());

    let started = Instant::now();
    let report = bench.apply(&rows);
    println!("built in {:.1?}: {:?}", started.elapsed(), report.folders.iter().map(|(_, name, games)| (name.as_deref().unwrap_or("-"), *games)).collect::<Vec<_>>());
    assert_eq!((report.added, report.problems.len()), (rows.len(), 0), "{:?}", report.problems);
    assert_eq!(report.folders.iter().map(|(_, _, games)| games).sum::<usize>(), rows.len());
    assert_eq!(check::library(&bench.library()).unwrap(), Vec::<String>::new());

    let started = Instant::now();
    let report = bench.apply(&rows);
    println!("checked again in {:.1?}", started.elapsed());
    assert_eq!(report.unchanged, rows.len());
    if let Some(keep) = std::env::var_os("CHRONOS_KEEP") {
        fs::rename(bench.usb(), &keep).unwrap();
    }
}
