//! `chronos-bulk`: from a folder of games to a USB drive the console can use.
//! Started without arguments (or with a folder dropped on it), it asks for
//! everything it needs.
use anyhow::{bail, ensure, Context, Result};
use m2_bulk::{
    apply::{self, Report},
    check, drive,
    facts::Facts,
    menu,
    plan::{self, Lineup, Row, Settings},
    plural, scan, setup, wrap, Event,
};
use std::{
    collections::HashSet,
    io::{BufRead, IsTerminal, Write},
    path::{Path, PathBuf},
    sync::Mutex,
};

const PLAN: &str = "chronos-plan.csv";
const HELP: &str = "chronos-bulk: put a whole folder of games on a PC Engine Mini USB drive

Run it without arguments, or drop your games folder on it, to be asked for
everything. For scripts:

  chronos-bulk plan GAMES [--covers FOLDER]... [--best-version]
                          [--prefer english,translated,japanese]
                          [--menu pce|tg16] [--out PLAN.CSV] [--fresh]
      Look through a games folder and write a plan you can edit. An existing
      plan is brought up to date and keeps your changes, unless --fresh is given.

  chronos-bulk build PLAN.CSV --usb DRIVE [--backup CONSOLE_BACKUP]
                          [--built-in-games] [--games FOLDER]
                          [--max-per-folder 49] [--remove-missing]
                          [--audio-kbps 192]
      Create or update the library. --backup is needed the first time.

  chronos-bulk check DRIVE
      Check a library against the console's limits.
";

/// Command-line options, each used at most once unless repeated on purpose.
struct Arguments {
    words: Vec<String>,
}

impl Arguments {
    fn flag(&mut self, name: &str) -> bool {
        let found = self.words.iter().position(|word| word == name);
        found.map(|index| self.words.remove(index)).is_some()
    }
    fn value(&mut self, name: &str) -> Result<Option<String>> {
        let Some(index) = self.words.iter().position(|word| word == name) else { return Ok(None) };
        ensure!(index + 1 < self.words.len(), "{name} needs a value");
        self.words.remove(index);
        Ok(Some(self.words.remove(index)))
    }
    fn position(&mut self, what: &str) -> Result<PathBuf> {
        ensure!(self.words.first().is_some_and(|word| !word.starts_with("--")), "Say which {what} to use");
        Ok(path(&self.words.remove(0)))
    }
    fn done(self) -> Result<()> {
        ensure!(self.words.is_empty(), "Not understood: {}\n\n{HELP}", self.words.join(" "));
        Ok(())
    }
}

/// Paths are often pasted with quotes, or as a bare drive letter.
fn path(text: &str) -> PathBuf {
    let text = text.trim().trim_matches(['"', '\'']);
    if text.len() == 2 && text.ends_with(':') {
        return PathBuf::from(format!("{text}\\"));
    }
    PathBuf::from(text)
}

struct Screen {
    line: Mutex<usize>,
    live: bool,
}

impl Screen {
    fn new() -> Self {
        Self { line: Mutex::new(0), live: std::io::stdout().is_terminal() }
    }
    /// One line that updates in place on a screen, or occasional lines in a log.
    fn show(&self, event: Event<'_>) {
        let mut width = self.line.lock().unwrap();
        match event {
            Event::Step(text) => {
                self.finish(&mut width);
                println!("{}...", text.trim_end_matches(['…', '.']));
            }
            Event::Note(text) => {
                self.finish(&mut width);
                println!("{}", wrap(&format!("Note: {text}")));
            }
            Event::Game { done, total, title, doing } => {
                let text = format!("  [{done}/{total}] {doing} {title}");
                let text: String = text.trim_end().chars().take(76).collect();
                if self.live {
                    print!("\r{text:<0$}", *width);
                    *width = text.chars().count();
                    let _ = std::io::stdout().flush();
                    if done == total {
                        self.finish(&mut width);
                    }
                } else if done == total || done % 50 == 0 {
                    println!("{text}");
                }
            }
        }
    }
    fn finish(&self, width: &mut usize) {
        if *width > 0 {
            println!();
            *width = 0;
        }
    }
}

fn make_plan(games: &Path, settings: &Settings, out: &Path, fresh: bool) -> Result<()> {
    println!("Looking through {} ...", games.display());
    let facts = Facts::bundled();
    let found = scan::scan(games, facts)?;
    let mut rows = plan::draft(games, &found, facts, settings)?;
    if out.exists() && !fresh {
        println!("Updating the existing plan; your changes to it are kept.");
        rows = plan::merge(plan::read(out)?, rows);
    }
    plan::write(out, &rows)?;
    describe_plan(&rows, &found.skipped)
}

fn list(title: &str, lines: &[String], most: usize) {
    if lines.is_empty() {
        return;
    }
    println!("\n{}", wrap(title));
    lines.iter().take(most).for_each(|line| println!("  - {line}"));
    if lines.len() > most {
        println!("  ... and {} more", lines.len() - most);
    }
}

fn describe_plan(rows: &[Row], skipped: &[(PathBuf, String)]) -> Result<()> {
    let count = |test: &dyn Fn(&&Row) -> bool| rows.iter().filter(test).count();
    println!("\nFound {}; {} will be added.", plural(rows.len(), "game"), count(&|row| row.include));
    let versions = count(&|row| !row.include && row.notes.contains("instead"));
    if versions > 0 {
        println!("{} of the same games left out.", plural(versions, "other version"));
    }
    let translated = count(&|row| row.include && row.notes.contains("fan translation"));
    if translated > 0 {
        println!("Includes {}.", plural(translated, "fan translation"));
    }
    match count(&|row| row.include && !row.cover.is_empty()) {
        0 => println!("None of them has cover art yet, so they get a title card."),
        covers => println!("{covers} have cover art; the others get a title card."),
    }
    let broken: Vec<String> = rows.iter().filter(|row| !row.include && row.notes.contains("on the console") && !row.notes.contains("instead")).map(|row| format!("{} ({})", row.title, row.notes)).collect();
    list("Left out because they are known not to work (set Include to yes to add them anyway):", &broken, 30);
    let skipped: Vec<String> = skipped.iter().map(|(path, reason)| format!("{}: {reason}", path.display())).collect();
    list("Files that were not used:", &skipped, 15);
    match menu::arrange(rows, menu::FOLDER_LIMIT) {
        Ok(menus) => {
            for menu in menus.iter().filter(|menu| !menu.folders.is_empty() || !menu.loose.is_empty()) {
                println!("\nGames in the {} menu:", menu.lineup.label());
                menu.folders.iter().for_each(|folder| println!("  {:<44} {:>3}", folder.name, folder.games.len()));
                if !menu.loose.is_empty() {
                    println!("  {:<44} {:>3}", "(directly on the main menu)", menu.loose.len());
                }
            }
        }
        Err(error) => println!("\nThis plan does not fit yet: {error:#}"),
    }
    Ok(())
}

struct Build {
    plan: PathBuf,
    games: PathBuf,
    usb: PathBuf,
    backup: Option<PathBuf>,
    built_in_games: bool,
    limit: usize,
    remove_missing: bool,
    audio_bitrate: i32,
}

/// Whether discs have to be converted but no System Card images are at hand.
fn needs_system_cards(plan: &Path, usb: &Path) -> Result<bool> {
    let is = |name: &str, extension: &str| name.to_lowercase().ends_with(extension);
    let rows = plan::read(plan)?;
    let stored = std::fs::read_dir(usb.join("library/published/roms")).into_iter().flatten().flatten();
    let available = stored.map(|entry| entry.file_name().to_string_lossy().into_owned()).chain(rows.iter().map(|row| row.file.clone())).any(|name| is(&name, ".pcd"));
    Ok(!available && rows.iter().any(|row| row.include && (is(&row.file, ".cue") || is(&row.file, ".chd"))))
}

fn build(build: &Build) -> Result<Report> {
    let rows = plan::read(&build.plan)?;
    menu::arrange(&rows, build.limit)?; // Before spending time on anything else.
    if let Some(problem) = drive::problem(&build.usb) {
        bail!("{problem}");
    }
    let screen = Screen::new();
    let progress = |event: Event<'_>| screen.show(event);
    let cache = tempfile::tempdir()?;
    let bios = match setup::state(&build.usb) {
        // Discs already in the library also hold the System Cards.
        setup::State::Ready => match &build.backup {
            Some(backup) => Some(m2_import::bios_from_dump(backup, cache.path())?),
            None => None,
        },
        setup::State::Older => {
            progress(Event::Step("Updating a library from an older version"));
            setup::upgrade(&build.usb)?;
            None
        }
        setup::State::Missing => {
            let backup = build.backup.as_deref().context(
                "There is no library here yet. Add --backup with the BACKUP folder you made from your console, so its menu can be copied",
            )?;
            setup::create(&build.usb, backup, build.built_in_games, cache.path(), &progress)?
        }
    };
    let report = apply::apply(
        &rows,
        &apply::Options {
            usb: build.usb.clone(),
            games: build.games.clone(),
            limit: build.limit,
            remove_missing: build.remove_missing,
            audio_bitrate: build.audio_bitrate,
            bios,
        },
        &progress,
    )?;
    let faults = check::startup(&build.usb);
    ensure!(faults.is_empty(), "The games are in place, but the console would ignore this drive:\n  {}", faults.join("\n  "));
    Ok(report)
}

fn describe_result(report: &Report, usb: &Path) {
    println!("\nDone. {} added, {} updated, {} unchanged, {} moved, {} removed.", report.added, report.updated, report.unchanged, report.moved, report.removed);
    for lineup in Lineup::BOTH {
        let folders: Vec<_> = report.folders.iter().filter(|(menu, _, _)| *menu == lineup).collect();
        if !folders.is_empty() {
            let games = folders.iter().map(|(_, _, games)| games).sum();
            println!("{}: {} in {}", lineup.label(), plural(games, "game"), plural(folders.len(), "place"));
        }
    }
    let problems: Vec<String> = report.problems.iter().map(|(game, reason)| format!("{game}: {reason}")).collect();
    list("These need your attention:", &problems, 40);
    list("Without cover art (a title card is shown):", &report.without_art, 20);
    let leftover = if report.removal_skipped {
        "Not found in your plan, but kept because some games in it could not be read (see above). Fix those or set them to \"no\", then build again:"
    } else {
        "In the library but no longer in your plan (kept; use --remove-missing to take them out):"
    };
    list(leftover, &report.leftover, 20);
    println!("\nThe library is in {}", usb.display());
    let note = drive::note(usb).unwrap_or_else(|| "The `game` and `library` folders must be at the top of the USB drive.".into());
    println!("{}", wrap(&note));
}

fn ask(question: &str) -> Result<String> {
    print!("\n{}\n> ", wrap(question));
    std::io::stdout().flush()?;
    let mut answer = String::new();
    ensure!(std::io::stdin().lock().read_line(&mut answer)? > 0, "No answer was given");
    Ok(answer.trim().to_owned())
}

fn yes(question: &str, default: bool) -> Result<bool> {
    loop {
        match ask(&format!("{question} [{}]", if default { "Y/n" } else { "y/N" }))?.to_lowercase().as_str() {
            "" => return Ok(default),
            "y" | "yes" => return Ok(true),
            "n" | "no" => return Ok(false),
            _ => println!("Please answer y or n."),
        }
    }
}

fn ask_folder(question: &str) -> Result<PathBuf> {
    loop {
        let answer = path(&ask(question)?);
        if answer.is_dir() {
            return Ok(answer);
        }
        println!("{}", wrap(&format!("There is no folder {}. You can also drag the folder into this window.", answer.display())));
    }
}

/// Asks until the folder is a console backup, including the System Cards that
/// converting discs needs, so that a mix-up shows before any long work.
fn ask_backup(question: &str) -> Result<PathBuf> {
    let cache = tempfile::tempdir()?;
    loop {
        let folder = setup::find_backup(&ask_folder(question)?);
        match m2_import::bios_from_dump(&folder, cache.path()) {
            Ok(_) => return Ok(folder),
            Err(error) => {
                if yes(&format!("This does not look like a complete backup: {error:#}\nUse it anyway?"), false)? {
                    return Ok(folder);
                }
            }
        }
    }
}

fn guided(games: Option<PathBuf>) -> Result<()> {
    println!("{}", wrap("This puts a folder of PC Engine and TurboGrafx-16 games on a USB drive for the Mini.\nNothing in your games folder is changed, apart from adding the plan file."));
    let games = match games {
        Some(games) => games,
        None => ask_folder("Where are your games?")?,
    };
    let file = games.join(PLAN);
    let update = !file.exists() || yes("There is already a plan in that folder. Bring it up to date with your games? Changes you made to it are kept.", true)?;
    if update {
        let mut settings = Settings::default();
        loop {
            let covers = ask("Where are your cover pictures? Press Enter if they are with the games, or if you have none.")?;
            if covers.is_empty() {
                break;
            }
            if path(&covers).is_dir() {
                settings.cover_folders.push(path(&covers));
                break;
            }
            println!("There is no folder {}", path(&covers).display());
        }
        settings.best_version_only = yes("If a game is there in several versions, keep only the best one?\n(Official English first, then fan translations, then Japanese.)", true)?;
        if settings.best_version_only && yes("Would you rather have fan translations before official English versions?", false)? {
            settings.preference = "translated,english,japanese".parse()?;
        }
        make_plan(&games, &settings, &file, false)?;
    }
    println!("\nYour plan is {}\n{}", file.display(), wrap("Open it in Excel or another spreadsheet to change titles, folders, covers or what to include. Save it as CSV and close it."));
    ask("Press Enter when the plan is ready.")?;
    let usb = loop {
        let usb = ask_folder("Which USB drive should it go on? For example F:")?;
        if let Some(problem) = drive::problem(&usb) {
            println!("{}", wrap(&problem));
            continue;
        }
        match drive::note(&usb) {
            Some(note) if !yes(&format!("{note}\nMake it there?"), true)? => {}
            _ => break usb,
        }
    };
    let (mut backup, mut built_in_games, mut remove_missing) = (None, false, false);
    if setup::state(&usb) == setup::State::Missing {
        backup = Some(ask_backup("Where is the backup of your console? This is the BACKUP folder made by setup.bat.")?);
        built_in_games = yes("Also include the games that came with the console, in a folder of their own?", true)?;
    } else {
        if needs_system_cards(&file, &usb)? {
            backup = Some(ask_backup("Converting CD games needs files from your console. Where is its backup, the BACKUP folder made by setup.bat?")?);
        }
        remove_missing = yes("Take out games that are no longer in your plan? Their save data is kept aside.", false)?;
    }
    let report = build(&Build {
        plan: file, games, usb: usb.clone(), backup, built_in_games, limit: menu::FOLDER_LIMIT, remove_missing,
        audio_bitrate: pcd_core::create::DEFAULT_AUDIO_BITRATE,
    })?;
    describe_result(&report, &usb);
    Ok(())
}

fn run(mut arguments: Arguments) -> Result<()> {
    match arguments.words.first().map(String::as_str) {
        Some("plan") => {
            arguments.words.remove(0);
            let mut settings = Settings { best_version_only: arguments.flag("--best-version"), ..Default::default() };
            while let Some(covers) = arguments.value("--covers")? {
                settings.cover_folders.push(path(&covers));
            }
            if let Some(order) = arguments.value("--prefer")? {
                settings.preference = order.parse()?;
                settings.best_version_only = true;
            }
            if let Some(menu) = arguments.value("--menu")? {
                settings.default_lineup = Lineup::from_label(&menu).with_context(|| format!("Unknown menu '{menu}'; use pce or tg16"))?;
            }
            let fresh = arguments.flag("--fresh");
            let out = arguments.value("--out")?.map(|out| path(&out));
            let games = arguments.position("games folder")?;
            arguments.done()?;
            let out = out.unwrap_or_else(|| games.join(PLAN));
            make_plan(&games, &settings, &out, fresh)?;
            println!("\nPlan saved to {}", out.display());
            Ok(())
        }
        Some("build") => {
            arguments.words.remove(0);
            let usb = arguments.value("--usb")?.map(|usb| path(&usb)).context("Say where the library goes with --usb")?;
            let backup = arguments.value("--backup")?.map(|backup| setup::find_backup(&path(&backup)));
            let games = arguments.value("--games")?.map(|games| path(&games));
            let limit = arguments.value("--max-per-folder")?.map_or(Ok(menu::FOLDER_LIMIT), |limit| limit.parse()).context("--max-per-folder needs a number")?;
            let kbps: i32 = arguments.value("--audio-kbps")?.map_or(Ok(192), |kbps| kbps.parse()).context("--audio-kbps needs a number")?;
            ensure!((64..=320).contains(&kbps), "--audio-kbps must be between 64 and 320");
            let (built_in_games, remove_missing) = (arguments.flag("--built-in-games"), arguments.flag("--remove-missing"));
            let plan = arguments.position("plan")?;
            arguments.done()?;
            let games = games.unwrap_or_else(|| plan.parent().unwrap_or(Path::new("")).to_owned());
            let report = build(&Build { plan, games, usb: usb.clone(), backup, built_in_games, limit, remove_missing, audio_bitrate: kbps * 1000 })?;
            describe_result(&report, &usb);
            Ok(())
        }
        Some("check") => {
            arguments.words.remove(0);
            let usb = arguments.position("drive")?;
            arguments.done()?;
            if let Some(problem) = drive::problem(&usb) {
                println!("{problem}");
            }
            let faults = check::drive(&usb)?;
            ensure!(faults.is_empty(), "The console would have trouble with this library:\n  {}", faults.join("\n  "));
            println!("The console should have no trouble with this library.");
            Ok(())
        }
        Some("--help" | "-h" | "help" | "/?") => {
            println!("{HELP}");
            Ok(())
        }
        Some("--version" | "-V") => {
            println!("chronos-bulk {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        // Windows passes a folder dropped on the program as its only argument.
        Some(folder) if arguments.words.len() == 1 && path(folder).is_dir() => guided(Some(path(folder))),
        None => guided(None),
        Some(_) => arguments.done(),
    }
}

fn main() {
    // Converting a collection takes a while; leave the computer usable meanwhile.
    let threads = std::thread::available_parallelism().map_or(1, |count| count.get().saturating_sub(1).max(1));
    let _ = rayon::ThreadPoolBuilder::new().num_threads(threads).build_global();
    let words: Vec<String> = std::env::args().skip(1).collect();
    let commands = HashSet::from(["plan", "build", "check"]);
    let interactive = words.first().map_or(true, |word| !commands.contains(word.as_str()) && !word.starts_with('-'));
    let result = run(Arguments { words });
    if let Err(error) = &result {
        eprintln!("\n{}", wrap(&format!("{error:#}")));
    }
    if interactive && std::io::stdin().is_terminal() {
        // Otherwise the window closes before anything can be read.
        println!("\nPress Enter to close.");
        let _ = std::io::stdin().lock().read_line(&mut String::new());
    }
    std::process::exit(i32::from(result.is_err()));
}
