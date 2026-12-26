//! From a games folder to a finished library, and what happens on later runs.
mod common;
use common::{json, Bench};
use m2_bulk::{
    check,
    plan::{self, Lineup, Settings},
};
use serde_json::json;
use std::{collections::HashMap, fs, path::PathBuf};

fn collection() -> Bench {
    let bench = Bench::new();
    bench.console_disc();
    bench.card("1. Shooters/Blazing Lazers (USA).pce", 1);
    bench.card("1. Shooters/Gunhed (Japan).pce", 2);
    bench.card("1. Shooters/R-Type (USA).pce", 3);
    bench.picture("1. Shooters/R-Type (USA).png", [200, 10, 10]);
    bench.disc("RPGs/Ys IV - The Dawn of Ys (Japan) [T-En by Someone v1.0]/Ys IV - The Dawn of Ys (Japan) [T-En by Someone v1.0]", 4);
    bench.picture("RPGs/Ys IV - The Dawn of Ys (Japan) [T-En by Someone v1.0]/front.jpg", [10, 10, 200]);
    bench.card("RPGs/Dungeon Explorer (USA).pce", 5);
    bench.card("TurboGrafx-16/Classics/Bonk's Adventure (USA).pce", 6);
    bench.card("Populous (Japan).pce", 7);
    bench.card("Legendary Axe, The (USA).pce", 8);
    bench.put("RPGs/readme.txt", b"not a game");
    bench.put("broken.pce", b"too short");
    bench
}
fn best() -> Settings {
    Settings { best_version_only: true, ..Settings::default() }
}
fn names(menu: &[(String, Vec<String>)]) -> Vec<(&str, Vec<&str>)> {
    menu.iter().map(|(folder, games)| (folder.as_str(), games.iter().map(String::as_str).collect())).collect()
}

#[test]
fn a_games_folder_becomes_a_library_the_console_accepts() {
    let bench = collection();
    let rows = bench.draft(&best());
    let row = |file: &str| rows.iter().find(|row| row.file.ends_with(file)).unwrap();
    assert!(!row("Gunhed (Japan).pce").include && row("Gunhed (Japan).pce").notes.contains("Blazing Lazers"));
    assert!(!row("Populous (Japan).pce").include && row("Populous (Japan).pce").notes.contains("does not work"));
    assert_eq!(row("Bonk's Adventure (USA).pce").lineup, Lineup::TurboGrafx);
    assert_eq!((row("R-Type (USA).pce").genre.as_str(), row("R-Type (USA).pce").region.as_str()), ("Shooter", "us"));

    // The plan has to survive being saved, as it is edited in a spreadsheet.
    let file = bench.games().join("chronos-plan.csv");
    plan::write(&file, &rows).unwrap();
    let report = bench.apply(&plan::read(&file).unwrap());
    assert_eq!((report.added, report.problems.len()), (6, 0), "{:?}", report.problems);
    assert_eq!(check::library(&bench.library()).unwrap(), Vec::<String>::new());
    assert_eq!(
        names(&bench.menu("jp")),
        [
            ("Shooters", vec!["Blazing Lazers", "R-Type"]),
            ("RPGs", vec!["Dungeon Explorer", "Ys IV - The Dawn of Ys"]),
            ("", vec!["The Legendary Axe"]),
        ]
    );
    assert_eq!(names(&bench.menu("us")), [("Classics", vec!["Bonk's Adventure"])]);

    let disc = json(bench.find("Ys IV - The Dawn of Ys").join("game.json"));
    assert_eq!(disc["rom"]["arch"], "tg16cd");
    assert_eq!(disc["rom"]["tg16cd_systemcard"], "super");
    assert_eq!(disc["rom"]["country"], "jp");
    assert_eq!(disc["rom"]["rom"], "Ys_IV_The_Dawn_of_Ys_J.pcd");
    let archive = pcd_core::PcdArchive::open(bench.library().join("published/roms/Ys_IV_The_Dawn_of_Ys_J.pcd")).unwrap();
    assert_eq!(archive.info()[0].tracks.len(), 2);

    let card = json(bench.find("R-Type").join("game.json"));
    assert_eq!((card["rom"]["arch"].as_str(), card["rom"]["country"].as_str()), (Some("tg16"), Some("us")));
    assert_eq!((card["display"]["csize"].as_u64(), card["genre"].as_u64()), (Some(0), Some(1)));
    let name = card["rom"]["rom"].as_str().unwrap();
    let stored = fs::read(bench.library().join("published/roms").join(name)).unwrap();
    assert_eq!(m2_mzs::unpack_default(&stored, name).unwrap(), common::card(3));
    let cover = image::open(bench.find("R-Type").join("cover.png")).unwrap().to_rgba8();
    assert_eq!((cover.dimensions(), cover.get_pixel(120, 120).0), ((240, 240), [200, 10, 10, 255]));
    assert!(report.without_art.contains(&"Blazing Lazers".to_owned()) && !report.without_art.contains(&"R-Type".to_owned()));
}

#[test]
fn running_again_without_changes_writes_nothing() {
    let bench = collection();
    let rows = bench.draft(&best());
    bench.apply(&rows);
    let before = bench.snapshot();
    let report = bench.apply(&bench.draft(&best()));
    assert_eq!((report.added, report.updated, report.moved, report.unchanged), (0, 0, 0, 6));
    let after = bench.snapshot();
    let changed: Vec<&PathBuf> = before.iter().zip(&after).filter(|(a, b)| a != b).map(|(a, _)| &a.0).collect();
    assert!(before.len() == after.len() && changed.is_empty(), "{changed:?}");
}

#[test]
fn saves_follow_a_game_that_is_renamed_and_moved() {
    let bench = collection();
    bench.apply(&bench.draft(&best()));
    let old = bench.find("Dungeon Explorer");
    fs::write(old.join("sram.bin"), b"my progress").unwrap();
    let id = json(old.join("game.json"))["game_id"].clone();
    // Reorganise the source: another name in another folder, same contents.
    fs::create_dir_all(bench.games().join("Favourites")).unwrap();
    fs::rename(bench.games().join("RPGs/Dungeon Explorer (USA).pce"), bench.games().join("Favourites/Best Game Ever (USA).pce")).unwrap();
    let report = bench.apply(&bench.draft(&best()));
    assert_eq!((report.added, report.moved), (0, 1));
    let new = bench.find("Best Game Ever");
    assert_ne!(new, old);
    assert_eq!(fs::read(new.join("sram.bin")).unwrap(), b"my progress");
    assert_eq!(json(new.join("game.json"))["game_id"], id);
    assert_eq!(fs::read_dir(bench.library().join("published/roms")).unwrap().count(), 7);
    assert!(check::library(&bench.library()).unwrap().is_empty());
}

#[test]
fn removed_games_go_only_when_asked_and_their_saves_are_kept() {
    let bench = collection();
    bench.apply(&bench.draft(&best()));
    fs::write(bench.find("Dungeon Explorer").join("sram.bin"), b"my progress").unwrap();
    fs::remove_file(bench.games().join("RPGs/Dungeon Explorer (USA).pce")).unwrap();
    fs::remove_file(bench.games().join("1. Shooters/R-Type (USA).pce")).unwrap();
    let mut rows = bench.draft(&best());
    let report = bench.apply(&rows);
    assert_eq!((report.removed, report.leftover.len()), (0, 2));
    assert!(bench.find("R-Type").join("game.json").exists());

    let mut options = bench.options();
    options.remove_missing = true;
    rows.retain(|row| !row.file.starts_with("TurboGrafx-16")); // The last game of its folder.
    let report = bench.apply_with(&rows, &options);
    assert_eq!(report.removed, 3);
    assert_eq!(bench.menu("us"), vec![]);
    assert!(!bench.library().join("us/FOLDER00").exists());
    let stored: Vec<String> = fs::read_dir(bench.library().join("published/roms")).unwrap().map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned()).collect();
    assert!(!stored.iter().any(|name| name.starts_with("R_Type") || name.starts_with("Dungeon")), "{stored:?}");
    assert!(stored.contains(&"CONSOLE.pcd".to_owned()));
    let kept: Vec<_> = bench.snapshot().into_iter().filter(|(path, _)| path.starts_with(bench.library().join("removed")) && path.ends_with("sram.bin")).collect();
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].1, b"my progress");
    assert!(check::library(&bench.library()).unwrap().is_empty());
}

#[test]
fn work_done_in_the_editor_is_respected() {
    let bench = collection();
    bench.apply(&bench.draft(&best()));
    let game = bench.find("Blazing Lazers");
    // A banner, screen mode and cover chosen in the editor.
    let mut data = json(game.join("game.json"));
    data["display"]["titlebar"] = json!(12);
    data["emulator"]["ScreenMode"] = json!(4);
    fs::write(game.join("game.json"), data.to_string()).unwrap();
    image::RgbaImage::from_pixel(240, 240, image::Rgba([1, 2, 3, 255])).save(game.join("cover.png")).unwrap();
    // A game added there by hand, in a folder this tool made.
    let folder = game.parent().unwrap();
    let own = folder.join("GAME90");
    fs::create_dir(&own).unwrap();
    let identity = m2_publish::identity::new_game_identity();
    let rom = data["rom"]["rom"].clone();
    fs::write(own.join("game.json"), json!({"game_id": identity.game_id, "native_region_tag": identity.native_region_tag,
        "display": {"name": "Mine", "name_eng": "Mine"}, "rom": {"arch": "tg16", "rom": rom}}).to_string()).unwrap();
    m2_publish::runtime_assets::prepare_entry_assets(&own).unwrap();
    let mut list = json(folder.join("gamelist.json"));
    list.as_array_mut().unwrap().push(json!({"folder": "GAME90", "sor_name": 9}));
    fs::write(folder.join("gamelist.json"), list.to_string()).unwrap();

    let mut rows = bench.draft(&best());
    rows.iter_mut().find(|row| row.title == "Blazing Lazers").unwrap().title = "Gunhed!".into();
    bench.apply(&rows);
    let game = bench.find("Gunhed!");
    let data = json(game.join("game.json"));
    assert_eq!((data["display"]["titlebar"].as_u64(), data["emulator"]["ScreenMode"].as_u64()), (Some(12), Some(4)));
    assert_eq!(image::open(game.join("cover.png")).unwrap().to_rgba8().get_pixel(9, 9).0, [1, 2, 3, 255]);
    assert_eq!(names(&bench.menu("jp"))[0], ("Shooters", vec!["Gunhed!", "Mine", "R-Type"]));
    assert!(check::library(&bench.library()).unwrap().is_empty());
}

#[test]
fn a_game_can_be_in_several_folders_with_separate_saves() {
    let bench = collection();
    let mut rows = bench.draft(&best());
    rows.iter_mut().find(|row| row.title == "R-Type").unwrap().folders.push("Favourites".into());
    let report = bench.apply(&rows);
    assert_eq!(report.added, 7);
    let menu = bench.menu("jp");
    assert!(names(&menu).contains(&("Favourites", vec!["R-Type"])));
    let entries: Vec<_> = bench.snapshot().into_iter().filter(|(path, _)| path.ends_with("game.json"))
        .map(|(_, bytes)| serde_json::from_slice::<serde_json::Value>(&bytes).unwrap()).filter(|game| game["display"]["name_eng"] == "R-Type").collect();
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0]["rom"]["rom"], entries[1]["rom"]["rom"]);
    assert_ne!(entries[0]["game_id"], entries[1]["game_id"]);
    assert_eq!(bench.apply(&rows).unchanged, 7);
}

#[test]
fn one_bad_game_does_not_stop_the_rest_and_discs_need_system_cards() {
    let bench = collection();
    fs::remove_file(bench.library().join("published/roms/CONSOLE.pcd")).unwrap();
    let mut rows = bench.draft(&best());
    rows.iter_mut().find(|row| row.title == "R-Type").unwrap().file = "gone.pce".into();
    rows.iter_mut().find(|row| row.title == "Dungeon Explorer").unwrap().cover = "RPGs/readme.txt".into();
    let report = bench.apply(&rows);
    let problems: HashMap<_, _> = report.problems.iter().cloned().collect();
    assert!(problems["gone.pce"].contains("no longer there"));
    assert!(problems.iter().any(|(file, reason)| file.ends_with(".cue") && reason.contains("console backup")), "{problems:?}");
    assert!(problems["Dungeon Explorer"].contains("cover not used"));
    assert_eq!(report.added, 4);
    assert!(check::library(&bench.library()).unwrap().is_empty());
}

#[test]
fn a_translated_disc_is_not_mistaken_for_the_original() {
    let bench = collection();
    bench.disc("CD/Game (Japan)/Game (Japan)", 50);
    bench.disc("CD/Game (Japan) [T-En by X]/Game (Japan) [T-En by X]", 50);
    // Same size and layout; the translation changes one byte of data.
    let track = bench.games().join("CD/Game (Japan) [T-En by X]/Game (Japan) [T-En by X] (Track 2).iso");
    let mut data = fs::read(&track).unwrap();
    data[9_999] ^= 1;
    fs::write(&track, &data).unwrap();
    let rows = bench.draft(&best());
    let chosen: Vec<_> = rows.iter().filter(|row| row.title == "Game" && row.include).collect();
    assert!(chosen.len() == 1 && chosen[0].file.contains("T-En"));
    let mut both = rows.clone();
    both.iter_mut().filter(|row| row.title == "Game").for_each(|row| row.include = true);
    bench.apply(&both);
    let stored = |name: &str| pcd_core::PcdArchive::open(bench.library().join("published/roms").join(name)).unwrap().data_chunk(0).unwrap();
    let (a, b) = (stored("Game_J.pcd"), stored("Game_J_2.pcd"));
    assert!(a != b && (a == data || b == data));
}

#[test]
fn lists_carry_the_ranks_for_every_sort_button() {
    let bench = Bench::new();
    for (name, seed) in [("Bonk's Adventure (USA)", 1), ("Blazing Lazers (USA)", 2), ("Alien Crush (USA)", 3), ("Dungeon Explorer (USA)", 4)] {
        bench.card(&format!("Mix/{name}.pce"), seed);
    }
    let mut rows = bench.draft(&best());
    bench.apply(&rows);
    let ranks = |field: &str| {
        let folder = bench.find("Alien Crush").parent().unwrap().to_owned();
        let mut items = json(folder.join("gamelist.json")).as_array().unwrap().clone();
        items.sort_by_key(|item| item[field].as_u64().unwrap());
        items.iter().map(|item| json(folder.join(item["folder"].as_str().unwrap()).join("game.json"))["display"]["name_eng"].as_str().unwrap().to_owned()).collect::<Vec<_>>()
    };
    assert_eq!(ranks("sor_name"), ["Alien Crush", "Blazing Lazers", "Bonk's Adventure", "Dungeon Explorer"]);
    assert_eq!(ranks("sor_date")[3], "Bonk's Adventure"); // 1990; the others are from 1989.
    assert_eq!(ranks("sor_pnum")[3], "Dungeon Explorer"); // Five players.
    // A chosen order replaces the alphabet.
    for (index, title) in ["Dungeon Explorer", "Bonk's Adventure", "Alien Crush", "Blazing Lazers"].iter().enumerate() {
        rows.iter_mut().find(|row| row.title == *title).unwrap().order = Some(index as u32 + 1);
    }
    bench.apply(&rows);
    assert_eq!(ranks("sor_name"), ["Dungeon Explorer", "Bonk's Adventure", "Alien Crush", "Blazing Lazers"]);
}

#[test]
fn an_interrupted_run_can_be_repeated() {
    let bench = collection();
    let rows = bench.draft(&best());
    bench.apply(&rows);
    fs::write(bench.find("Dungeon Explorer").join("sram.bin"), b"my progress").unwrap();
    let finished = bench.menu("jp");
    // Stopped after moving games into a new folder, before any list was written.
    let (shooter, explorer) = (bench.find("R-Type"), bench.find("Dungeon Explorer"));
    let new = bench.library().join("jp/FOLDER07");
    fs::create_dir(&new).unwrap();
    fs::rename(&shooter, new.join("GAME000")).unwrap();
    fs::rename(&explorer, new.join("GAME001")).unwrap();
    fs::create_dir(new.join("GAME002")).unwrap(); // Created but not yet written.
    fs::write(bench.library().join("published/roms/.chronos-unfinished-abc"), b"half a disc").unwrap();

    let report = bench.apply(&rows);
    assert_eq!((report.added, report.problems.len()), (0, 0), "{:?}", report.problems);
    assert_eq!(bench.menu("jp"), finished);
    assert_eq!(fs::read(bench.find("Dungeon Explorer").join("sram.bin")).unwrap(), b"my progress");
    assert!(!bench.library().join("published/roms/.chronos-unfinished-abc").exists() && !new.exists());
    assert!(check::library(&bench.library()).unwrap().is_empty());
}

#[test]
fn folders_made_elsewhere_are_kept_after_the_planned_ones() {
    let bench = collection();
    // As left by including the console's own games, or by the editor.
    let folder = bench.library().join("jp/FOLDER00");
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("folder.json"), r#"{"name": "Built-in games"}"#).unwrap();
    fs::write(folder.join("gamelist.json"), "[]").unwrap();
    m2_publish::runtime_assets::prepare_entry_assets(&folder).unwrap();
    fs::write(bench.library().join("jp/gamelist.json"), r#"[{"folder": "FOLDER00", "sor_name": 0}]"#).unwrap();
    let rows = bench.draft(&best());
    for _ in 0..2 {
        bench.apply(&rows);
        let menu = bench.menu("jp");
        assert_eq!(names(&menu).iter().map(|(name, _)| *name).collect::<Vec<_>>(), ["Shooters", "RPGs", "Built-in games", ""]);
        assert!(check::library(&bench.library()).unwrap().is_empty());
    }
}

#[test]
fn games_are_not_removed_because_their_files_cannot_be_read() {
    let bench = collection();
    let mut rows = bench.draft(&best());
    bench.apply(&rows);
    let menu = bench.menu("jp");
    let removing = m2_bulk::apply::Options { remove_missing: true, ..bench.options() };

    // The drive with the games is not connected.
    let away = bench.dir.path().join("unplugged");
    fs::rename(bench.games(), &away).unwrap();
    let error = m2_bulk::apply::apply(&rows, &removing, &|_: m2_bulk::Event<'_>| {}).unwrap_err().to_string();
    assert!(error.contains("nothing was changed"), "{error}");
    assert_eq!(bench.menu("jp"), menu);
    fs::rename(&away, bench.games()).unwrap();

    // One file is gone, and another game was switched off.
    let set_off = |rows: &mut Vec<plan::Row>, title: &str| rows.iter_mut().find(|row| row.title == title).unwrap().include = false;
    set_off(&mut rows, "R-Type");
    fs::remove_file(bench.games().join("RPGs/Dungeon Explorer (USA).pce")).unwrap();
    let report = bench.apply_with(&rows, &removing);
    assert_eq!((report.removed, report.removal_skipped, report.leftover.len()), (0, true, 2));
    assert!(bench.find("Dungeon Explorer").exists() && bench.find("R-Type").exists());

    set_off(&mut rows, "Dungeon Explorer");
    let report = bench.apply_with(&rows, &removing);
    assert_eq!((report.removed, report.removal_skipped), (2, false));
    assert!(check::library(&bench.library()).unwrap().is_empty());
}

#[test]
fn stored_games_that_nothing_uses_are_deleted() {
    let bench = collection();
    let mut rows = bench.draft(&best());
    bench.apply(&rows);
    // As if a run had stopped before placing a game that then left the plan.
    let entry = bench.find("R-Type");
    let file = json(entry.join("game.json"))["rom"]["rom"].as_str().unwrap().to_owned();
    let stored = bench.library().join("published/roms").join(file);
    fs::remove_dir_all(&entry).unwrap();
    rows.iter_mut().find(|row| row.title == "R-Type").unwrap().include = false;
    assert!(stored.exists());
    let report = bench.apply(&rows);
    assert_eq!((report.added, report.unchanged), (0, 5));
    assert!(!stored.exists() && bench.library().join("published/roms/CONSOLE.pcd").exists());
    assert!(check::library(&bench.library()).unwrap().is_empty());
}
