//! Checking a library against the rules of the console's own reader
//! (`console-mod/hook-src/catalog_library.h`), so problems show up here rather
//! than as an error on the television.
use crate::menu::{FOLDER_LIMIT, MENU_LIMIT};
use anyhow::Result;
use serde_json::Value;
use std::{collections::HashSet, fs, path::Path};

const FILE_LIMIT: u64 = 32 * 1024;
/// All metadata of one folder is held in a buffer of this size.
const FOLDER_BYTES: u64 = 256 * 1024;
const PATH_LIMIT: usize = 224;

struct Checker<'a> {
    library: &'a Path,
    faults: Vec<String>,
}

impl Checker<'_> {
    fn fault(&mut self, path: &Path, message: impl std::fmt::Display) {
        let shown = path.strip_prefix(self.library).unwrap_or(path);
        self.faults.push(format!("{}: {message}", crate::plan::portable(shown)));
    }

    fn json(&mut self, path: &Path, bytes: &mut u64) -> Option<Value> {
        let length = fs::metadata(path).map_or(0, |info| info.len());
        *bytes += length;
        if length > FILE_LIMIT {
            self.fault(path, "is larger than the console accepts");
        }
        match fs::read(path).map_err(anyhow::Error::from).and_then(|bytes| Ok(serde_json::from_slice(&bytes)?)) {
            Ok(value) => Some(value),
            Err(error) => {
                self.fault(path, error);
                None
            }
        }
    }

    fn picture(&mut self, entry: &Path, bytes: &mut u64) {
        let path = entry.join("runtime/assets.json");
        let Some(assets) = self.json(&path, bytes) else { return };
        for name in ["cover_path", "thumb_path"] {
            let file = assets[name].as_str().map(|name| entry.join(format!("{name}.m")));
            if !file.is_some_and(|file| file.is_file()) {
                self.fault(&path, format!("its {name} picture is missing"));
            }
        }
    }

    fn game(&mut self, entry: &Path, game: &Value, tags: &mut HashSet<String>) {
        let tag = game["native_region_tag"].as_str().unwrap_or("");
        if !m2_publish::identity::valid_native_tag(tag) || !game["game_id"].as_str().is_some_and(m2_publish::identity::valid_game_id) {
            self.fault(entry, "has no valid save identity");
        } else if !tags.insert(tag.to_owned()) {
            self.fault(entry, "shares its save identity with another game in the folder");
        }
        if !matches!(game["rom"]["arch"].as_str(), Some("tg16" | "sgx" | "tg16cd")) {
            self.fault(entry, "has an unknown machine type");
        }
        let name = game["rom"]["rom"].as_str().unwrap_or("");
        match m2_publish::rom_store::console_name(name) {
            Ok(file) if !file.is_ascii() => self.fault(entry, format!("the console cannot open the file name {file}")),
            Ok(file) if self.library.join("published/roms").join(&file).is_file() => {}
            _ => self.fault(entry, format!("its game file is missing ({name})")),
        }
    }

    fn folder(&mut self, directory: &Path, inside: bool) {
        let mut bytes = 0;
        let Some(list) = self.json(&directory.join("gamelist.json"), &mut bytes) else { return };
        let Some(list) = list.as_array() else {
            return self.fault(directory, "its game list is not a list");
        };
        let limit = if inside { FOLDER_LIMIT } else { MENU_LIMIT };
        if list.len() > limit {
            self.fault(directory, format!("has {} entries; the console shows at most {limit}", list.len()));
        }
        let (mut names, mut tags) = (HashSet::new(), HashSet::new());
        for item in list {
            let name = item["folder"].as_str().unwrap_or("");
            let entry = directory.join(name);
            let relative = entry.strip_prefix(self.library).map_or(0, |path| path.as_os_str().len());
            if name.is_empty() || !name.is_ascii() || name.len() > 120 || relative > PATH_LIMIT {
                self.fault(directory, format!("the console cannot open the entry \"{name}\""));
                continue;
            }
            if !names.insert(name.to_uppercase()) {
                self.fault(&entry, "is listed twice");
            }
            if name.starts_with("FOLDER") {
                if inside {
                    self.fault(&entry, "folders cannot be inside other folders");
                    continue;
                }
                self.json(&entry.join("folder.json"), &mut bytes);
                self.folder(&entry, true);
            } else if let Some(game) = self.json(&entry.join("game.json"), &mut bytes) {
                self.game(&entry, &game, &mut tags);
            }
            self.picture(&entry, &mut bytes);
        }
        if bytes > FOLDER_BYTES {
            self.fault(directory, "holds more information than the console can load at once");
        }
    }
}

/// What the console's startup script insists on (`console-mod/pce-usb-lib.sh`).
/// If anything is wrong it does not complain, but starts without the drive.
pub fn startup(usb: &Path) -> Vec<String> {
    let mut faults = Vec::new();
    for (name, present) in [
        ("game/m2engage", usb.join("game/m2engage").is_file()),
        ("library/published/roms", usb.join("library/published/roms").is_dir()),
        ("library/published/save/data_008_0000.bin", usb.join("library/published/save/data_008_0000.bin").is_file()),
    ] {
        if !present {
            faults.push(format!("{name}: is missing"));
        }
    }
    if fs::read_dir(usb.join("game/save")).is_ok_and(|mut files| files.next().is_some()) {
        faults.push("game/save: must be empty, as saves belong in library/published/save".into());
    }
    faults
}

/// Everything that would keep a drive from working in the console.
pub fn drive(usb: &Path) -> Result<Vec<String>> {
    let mut faults = startup(usb);
    faults.extend(library(&usb.join("library"))?);
    Ok(faults)
}

/// Problems the console would have with a library; empty if there are none.
pub fn library(library: &Path) -> Result<Vec<String>> {
    let mut checker = Checker { library, faults: Vec::new() };
    if !m2_publish::source_library::enabled(library) {
        checker.fault(library, "is not a prepared library");
    }
    if let Err(error) = m2_publish::load_library(library) {
        checker.fault(library, error);
    }
    for lineup in ["jp", "us"] {
        checker.folder(&library.join(lineup), false);
    }
    Ok(checker.faults)
}
