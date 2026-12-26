//! From a console backup and an empty USB drive to a finished library, both
//! through the library and as someone at the keyboard would do it.
mod common;
use common::Bench;
use m2_bulk::{apply::Options, check, plan::Settings, setup};
use std::{
    ffi::OsStr,
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};

const BUILT_IN: &str = "Built-in games";

fn collection() -> Bench {
    let bench = Bench::blank();
    bench.card("1. Shooters/Blazing Lazers (USA).pce", 1);
    bench.card("1. Shooters/Gunhed (Japan).pce", 2);
    bench.disc("RPGs/Ys IV - The Dawn of Ys (Japan) [T-En by Someone]/Ys IV - The Dawn of Ys (Japan) [T-En by Someone]", 4);
    bench.card("TurboGrafx-16/Classics/Bonk's Adventure (USA).pce", 6);
    bench
}
fn expected(folders: &[(&str, &[&str])]) -> Vec<(String, Vec<String>)> {
    folders.iter().map(|(folder, games)| (folder.to_string(), games.iter().map(|game| game.to_string()).collect())).collect()
}
fn assert_complete(bench: &Bench) {
    assert_eq!(check::drive(&bench.usb()).unwrap(), Vec::<String>::new());
    assert_eq!(
        bench.menu("jp"),
        expected(&[
            ("Shooters", &["Blazing Lazers"]),
            ("RPGs", &["Ys IV - The Dawn of Ys"]),
            (BUILT_IN, &["Console Card", "Console Disc"]),
        ])
    );
    assert_eq!(bench.menu("us"), expected(&[("Classics", &["Bonk's Adventure"]), (BUILT_IN, &["Console Card US"])]));
}

fn text(text: &str) -> &OsStr {
    text.as_ref()
}

/// Answers are given in order; the program must not wait for more.
fn run(arguments: &[&OsStr], answers: &str) -> (bool, String) {
    let mut program = Command::new(env!("CARGO_BIN_EXE_chronos-bulk"))
        .args(arguments)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // It may end before reading everything.
    let _ = program.stdin.take().unwrap().write_all(answers.as_bytes());
    let output = program.wait_with_output().unwrap();
    let said = [output.stdout, output.stderr].concat();
    (output.status.success(), String::from_utf8(said).unwrap())
}

#[test]
fn a_console_backup_becomes_a_library_that_takes_games() {
    for console in ["40", "41"] {
        let bench = collection();
        let backup = bench.console_backup(console);
        let cache = tempfile::tempdir().unwrap();
        assert_eq!(setup::state(&bench.usb()), setup::State::Missing);
        let bios = setup::create(&bench.usb(), &backup, true, cache.path(), &|_| {}).unwrap();
        assert!(bios.is_some());
        assert_eq!(setup::state(&bench.usb()), setup::State::Ready);
        assert_eq!(check::library(&bench.library()).unwrap(), Vec::<String>::new());
        assert_eq!(bench.menu("jp"), expected(&[(BUILT_IN, &["Console Card", "Console Disc"])]));
        let cover = image::open(bench.find("Console Disc").join("cover.png")).unwrap().to_rgba8();
        assert_eq!((cover.dimensions(), cover.get_pixel(120, 120).0), ((240, 240), [30, 30, 200, 255]));

        let rows = bench.draft(&Settings { best_version_only: true, ..Settings::default() });
        let report = bench.apply_with(&rows, &Options { bios, ..bench.options() });
        assert_eq!((report.added, report.problems.len()), (3, 0), "{:?}", report.problems);
        assert_complete(&bench);
    }
}

#[test]
fn a_backup_without_the_games_partition_changes_nothing() {
    let bench = collection();
    let backup = bench.dir.path().join("BACKUP");
    fs::create_dir(&backup).unwrap();
    fs::write(backup.join("mmcblk0p7"), b"only the system").unwrap();
    let cache = tempfile::tempdir().unwrap();
    assert!(setup::create(&bench.usb(), &backup, true, cache.path(), &|_| {}).is_err());
    assert_eq!(fs::read_dir(bench.usb()).unwrap().count(), 0);
}

/// `setup.bat` saves each partition as a file without an extension.
#[cfg(target_os = "linux")]
#[test]
fn the_games_partition_saved_by_setup_bat_is_read_directly() {
    let bench = collection();
    let files = bench.console_backup("40");
    let backup = bench.dir.path().join("old hack/BACKUP");
    fs::create_dir_all(&backup).unwrap();
    fs::write(backup.join("mmcblk0p7"), vec![0; 4096]).unwrap();
    fs::write(backup.join("mmcblk0p10"), vec![0; 4096]).unwrap();
    let made = Command::new("mke2fs")
        .args(["-q", "-t", "ext4", "-O", "none,has_journal,filetype,extent,sparse_super,large_file", "-d"])
        .args([files.join("game"), backup.join("mmcblk0p9")])
        .arg("64M")
        .status()
        .expect("This test needs mke2fs from e2fsprogs");
    assert!(made.success());
    let cache = tempfile::tempdir().unwrap();
    // The folder with setup.bat is as good as the one inside it.
    assert_eq!(setup::find_backup(&bench.dir.path().join("old hack")), backup);
    assert_eq!(setup::find_backup(&backup), backup);
    assert!(setup::create(&bench.usb(), &backup, true, cache.path(), &|_| {}).unwrap().is_some());
    assert_eq!(bench.menu("us"), expected(&[(BUILT_IN, &["Console Card US"])]));
    assert_eq!(check::library(&bench.library()).unwrap(), Vec::<String>::new());
}

#[test]
fn the_program_asks_for_everything_it_needs() {
    let bench = collection();
    let backup = bench.console_backup("40");
    let (games, usb) = (bench.games(), bench.usb());
    // No separate covers, best versions only, official English first, plan is fine.
    let plan = "no such folder\n\n\n\n\n";
    // Windows also asks whether this folder is meant, as it is not a USB drive.
    // Then the wrong folder is given for the backup, and corrected.
    let answers = format!("{plan}{}\n\n{}\n\n{}\n\n", usb.display(), games.display(), backup.display());
    let (worked, said) = run(&[games.as_os_str()], &answers);
    assert!(worked, "{said}");
    assert!(said.contains("does not look like a complete backup"), "{said}");
    assert!(said.contains("Done. 3 added, 0 updated, 0 unchanged, 0 moved, 0 removed."), "{said}");
    assert_complete(&bench);

    // The next time it only needs to be told where things are.
    bench.card("RPGs/Neutopia (USA).pce", 7);
    let (worked, said) = run(&[games.as_os_str()], &format!("\n{plan}{}\n\n\n", usb.display()));
    assert!(worked, "{said}");
    assert!(said.contains("Done. 1 added, 0 updated, 3 unchanged, 0 moved, 0 removed."), "{said}");
    let (worked, said) = run(&[text("check"), usb.as_os_str()], "");
    assert!(worked && said.contains("no trouble"), "{said}");
}

#[test]
fn commands_work_without_questions_and_report_mistakes() {
    let bench = collection();
    let backup = bench.console_backup("41");
    let (games, usb, plan) = (bench.games(), bench.usb(), bench.games().join("chronos-plan.csv"));
    let build = |more: &[&OsStr]| {
        let mut arguments = vec![text("build"), plan.as_os_str(), text("--usb"), usb.as_os_str()];
        arguments.extend(more);
        run(&arguments, "")
    };

    let (worked, said) = run(&[text("plan"), games.as_os_str(), text("--best-version")], "");
    assert!(worked && said.contains("Found 4 games; 3 will be added."), "{said}");
    let (worked, said) = build(&[]);
    assert!(!worked && said.contains("--backup"), "{said}");
    assert_eq!(fs::read_dir(&usb).unwrap().count(), 0);
    let (worked, said) = build(&[text("--backup"), backup.as_os_str(), text("--built-in-games")]);
    assert!(worked, "{said}");
    assert_complete(&bench);
    // Without the backup, System Cards come from the discs already there.
    bench.disc("RPGs/Exile (USA)/Exile (USA)", 8);
    assert!(run(&[text("plan"), games.as_os_str(), text("--best-version")], "").0);
    let (worked, said) = build(&[]);
    assert!(worked && said.contains("Done. 1 added, 0 updated, 3 unchanged"), "{said}");

    // The console would quietly start without this drive.
    fs::write(usb.join("game/save/old.bin"), b"from an older drive").unwrap();
    let (worked, said) = run(&[text("check"), usb.as_os_str()], "");
    assert!(!worked && said.contains("game/save"), "{said}");

    let (worked, said) = run(&[text("check"), Path::new("not a drive").as_os_str()], "");
    assert!(!worked, "{said}");
    let (worked, said) = run(&[text("biuld")], "");
    assert!(!worked && said.contains("biuld"), "{said}");
}

#[test]
fn the_editor_can_open_the_result_and_leaves_it_as_it_is() {
    let bench = collection();
    let backup = bench.console_backup("40");
    let cache = tempfile::tempdir().unwrap();
    let bios = setup::create(&bench.usb(), &backup, true, cache.path(), &|_| {}).unwrap();
    let rows = bench.draft(&Settings { best_version_only: true, ..Settings::default() });
    let options = Options { bios, ..bench.options() };
    bench.apply_with(&rows, &options);
    let before = bench.snapshot();

    // The same steps as `load_library` in the editor.
    let library = bench.library();
    assert_eq!(m2_publish::identity::migrate_library(&library).unwrap(), 0);
    assert_eq!(m2_publish::rom_store::migrate_with_progress(&library, &|_, _, _| {}).unwrap(), 0);
    assert!(m2_publish::source_library::can_prepare(&library));
    m2_publish::source_library::prepare(&library, &library.join("templates")).unwrap();
    // It may add what it needs for saves, but changes nothing that is there.
    let after: std::collections::HashMap<_, _> = bench.snapshot().into_iter().collect();
    for (path, bytes) in &before {
        assert_eq!(after.get(path), Some(bytes), "{}", path.display());
    }
    assert_complete(&bench);

    let report = bench.apply_with(&rows, &options);
    assert_eq!((report.unchanged, report.added, report.updated, report.moved), (3, 0, 0, 0));
    assert_complete(&bench);
}

#[test]
fn unreadable_system_cards_are_explained_and_cards_still_added() {
    let bench = collection();
    let backup = bench.console_backup("40");
    fs::write(backup.join("game/system/roms/disc_j.pcd"), b"damaged").unwrap();
    let (games, usb, plan) = (bench.games(), bench.usb(), bench.games().join("chronos-plan.csv"));
    assert!(run(&[text("plan"), games.as_os_str(), text("--best-version")], "").0);
    let (worked, said) = run(&[text("build"), plan.as_os_str(), text("--usb"), usb.as_os_str(), text("--backup"), backup.as_os_str()], "");
    assert!(worked && said.contains("Done. 2 added"), "{said}");
    assert!(said.contains("Note: The System Cards could not be read") && said.contains("disc_j.pcd"), "{said}");
    assert!(said.contains("Ys IV") && said.contains("System Card files from your own console"), "{said}");
}

/// For trying the program by hand without a console.
#[test]
#[ignore = "only writes a made-up console backup to the new folder CHRONOS_SAMPLE"]
fn write_a_sample_backup() {
    let target = std::env::var_os("CHRONOS_SAMPLE").expect("CHRONOS_SAMPLE is not set");
    let bench = Bench::blank();
    fs::rename(bench.console_backup("40"), target).unwrap();
}
