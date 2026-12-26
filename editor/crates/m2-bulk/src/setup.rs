//! Preparing a library on the USB drive from a backup of the user's console.
use crate::{covers, Event, Progress};
use anyhow::{ensure, Context, Result};
use m2_import::BiosConfig;
use m2_publish::{identity::atomic_write_json, runtime_assets::prepare_entry_assets};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// Ready for games.
    Ready,
    /// Made by an older version; opening it converts it.
    Older,
    Missing,
}

pub fn state(usb: &Path) -> State {
    let library = usb.join("library");
    if m2_publish::source_library::enabled(&library) {
        State::Ready
    } else if library.is_dir() && usb.join("game/m2engage").is_file() {
        State::Older
    } else {
        State::Missing
    }
}

/// Convert a library made by an older editor. Its games and saves are kept.
pub fn upgrade(usb: &Path) -> Result<()> {
    let library = usb.join("library");
    m2_publish::source_library::prepare(&library, &library.join("templates"))?;
    Ok(())
}

/// `setup.bat` keeps the partitions in a folder beside it, which is easily
/// confused with the one that contains it.
pub fn find_backup(folder: &Path) -> PathBuf {
    let inside = folder.join("BACKUP");
    let has_games = |folder: &Path| folder.join("mmcblk0p9").is_file();
    if !has_games(folder) && has_games(&inside) { inside } else { folder.to_owned() }
}

/// Create `game` and `library`. The System Card files found in the backup are
/// left in `cache` for converting discs.
pub fn create(usb: &Path, backup: &Path, built_in_games: bool, cache: &Path, progress: Progress<'_>) -> Result<Option<BiosConfig>> {
    let result = m2_import::create_library(backup, usb, built_in_games, cache, &|update| match (update.completed, update.total) {
        (Some(done), Some(total)) => progress(Event::Game { done: done as usize, total: total as usize, title: "", doing: &update.message }),
        _ => progress(Event::Step(&update.message)),
    })
    .context("Create the library from the console backup")?;
    if result.bios.is_none() {
        progress(Event::Note("The System Cards could not be read from the CD games in the backup, so CDs cannot be converted yet."));
    }
    // Left out: advice about the settings of the editor.
    result.warnings.iter().filter(|warning| !warning.contains("in Settings")).for_each(|warning| progress(Event::Note(warning)));
    if built_in_games {
        shelve_built_in(&usb.join("library"))?;
    }
    Ok(result.bios)
}

/// Put the console's own games into one folder per menu, because the main menu
/// has too few places for them and a whole collection of folders.
fn shelve_built_in(library: &Path) -> Result<()> {
    for lineup in ["jp", "us"] {
        let root = library.join(lineup);
        let list: Vec<Value> = serde_json::from_slice(&fs::read(root.join("gamelist.json"))?)?;
        if list.is_empty() {
            continue;
        }
        let folder = root.join("FOLDER00");
        ensure!(!folder.exists(), "{} already exists", folder.display());
        fs::create_dir(&folder)?;
        let mut art = Vec::new();
        for item in &list {
            let name = item["folder"].as_str().context("Invalid game list")?;
            fs::rename(root.join(name), folder.join(name)).with_context(|| format!("Move {name}"))?;
            if art.len() < 4 {
                art.extend(covers::open(&folder.join(name).join("cover.png")).map(|image| covers::fit(&image, covers::SIZE, covers::SIZE)));
            }
        }
        covers::mosaic(&art).save(folder.join("cover.png"))?;
        let write = |path: &Path, value: &Value| atomic_write_json(path, value).map_err(anyhow::Error::msg);
        write(&folder.join("folder.json"), &json!({"name": "Built-in games"}))?;
        write(&folder.join("gamelist.json"), &Value::Array(list))?;
        prepare_entry_assets(&folder)?;
        write(
            &root.join("gamelist.json"),
            &json!([{"folder": "FOLDER00", "sor_date": 0, "sor_demo": 0, "sor_genr": 0, "sor_name": 0, "sor_pnum": 0}]),
        )?;
    }
    m2_publish::source_library::metadata_changed(library)?;
    Ok(())
}
