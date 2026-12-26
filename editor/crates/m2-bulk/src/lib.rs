//! Turn a folder of games into a complete USB library for the PC Engine Mini,
//! CoreGrafx Mini or TurboGrafx-16 Mini.
//!
//! [`scan`] finds the games, [`plan`] proposes titles, folders and covers as a
//! spreadsheet the user can change, and [`apply`] brings the library in line
//! with it. `docs/BULK-IMPORT.md` describes the whole process.
pub mod apply;
pub mod check;
pub mod choose;
pub mod covers;
mod dates;
pub mod drive;
pub mod facts;
pub mod hucard;
pub mod menu;
pub mod names;
pub mod plan;
mod roms;
pub mod scan;
pub mod setup;

/// Something to show while work is going on.
pub enum Event<'a> {
    Step(&'a str),
    Game { done: usize, total: usize, title: &'a str, doing: &'a str },
}

/// "1 game", "12 games".
pub fn plural(count: usize, thing: &str) -> String {
    format!("{count} {thing}{}", if count == 1 { "" } else { "s" })
}

/// Called from several threads at once.
pub type Progress<'a> = &'a (dyn Fn(Event<'_>) + Sync);
