//! Writing a plan into a USB library.
//!
//! Running it again updates the library in place. Entries are recognised by
//! their contents, moved rather than recreated, and keep their save data and
//! anything changed in the editor. Games added in the editor are left alone.
use crate::{
    covers,
    facts::Kind,
    menu::{self, Menu, FOLDER_LIMIT, MENU_LIMIT},
    names::sort_key,
    plan::{Case, Lineup, Row},
    roms::{digest, Pool, Wanted},
    scan::PICTURES,
    Event, Progress,
};
use anyhow::{bail, ensure, Context, Result};
use m2_import::BiosConfig;
use m2_publish::{identity, runtime_assets::prepare_entry_assets, save_format::atomic_write};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
};

/// Our notes inside `game.json` and `folder.json`. The console ignores them and
/// the editor preserves them in games.
const TAG: &str = "chronos_bulk";
/// Where entries with save data go when their game leaves the plan.
const REMOVED: &str = "removed";

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Tag {
    /// Content key of the ROM.
    rom: String,
    /// Folder name in the plan.
    folder: String,
    released: String,
    /// Digest of the cover this tool wrote, to notice changes made since.
    art: String,
    /// What that cover was made from.
    art_from: String,
}

impl Tag {
    fn of(value: &Value) -> Option<Self> {
        serde_json::from_value(value.get(TAG)?.clone()).ok()
    }
}

#[derive(Clone, Debug)]
pub struct Options {
    /// Drive or folder holding `game` and `library`.
    pub usb: PathBuf,
    /// Folder the plan's files are relative to.
    pub games: PathBuf,
    pub limit: usize,
    /// Take out entries whose game is no longer in the plan.
    pub remove_missing: bool,
    pub audio_bitrate: i32,
    pub bios: Option<BiosConfig>,
}

#[derive(Debug, Default)]
pub struct Report {
    pub added: usize,
    pub updated: usize,
    pub unchanged: usize,
    pub moved: usize,
    pub removed: usize,
    /// Menu, folder name and number of games; no name for the main menu.
    pub folders: Vec<(Lineup, Option<String>, usize)>,
    /// Games or covers that could not be used, with the reason.
    pub problems: Vec<(String, String)>,
    /// Titles shown with a placeholder.
    pub without_art: Vec<String>,
    /// Entries from earlier runs that the plan no longer contains.
    pub leftover: Vec<String>,
    /// Nothing was taken out, because an unreadable file could be any of them.
    pub removal_skipped: bool,
}

/// A game directory already in the library.
#[derive(Clone)]
struct Entry {
    path: PathBuf,
    item: Value,
    game: Value,
    tag: Option<Tag>,
}

impl Entry {
    fn read(parent: &Path, item: &Value) -> Result<Self> {
        let path = parent.join(directory_name(item)?);
        let file = path.join("game.json");
        let game: Value = serde_json::from_slice(&fs::read(&file).with_context(|| format!("Read {}", file.display()))?)
            .with_context(|| format!("{} is damaged", file.display()))?;
        Ok(Self { tag: Tag::of(&game), path, item: item.clone(), game })
    }
    fn title(&self) -> String {
        let text = |name: &str| self.game["display"][name].as_str().unwrap_or("").to_owned();
        if text("name_eng").is_empty() { text("name") } else { text("name_eng") }
    }
    fn has_saves(&self) -> bool {
        self.path.join("sram.bin").exists() || fs::read_dir(self.path.join("saves")).is_ok_and(|mut files| files.next().is_some())
    }
}

/// A folder directory already in the library.
struct Shelf {
    path: PathBuf,
    item: Value,
    name: String,
    /// Whether this tool created it.
    ours: bool,
    entries: Vec<Entry>,
}

enum Item {
    Game(Entry),
    Folder(Shelf),
}

fn directory_name(item: &Value) -> Result<&str> {
    item["folder"].as_str().context("A game list contains an entry without a folder")
}

fn read_list(directory: &Path) -> Result<Vec<Value>> {
    let path = directory.join("gamelist.json");
    match fs::read(&path) {
        Ok(bytes) => serde_json::from_slice(&bytes).with_context(|| format!("{} is damaged", path.display())),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(error).with_context(|| format!("Read {}", path.display())),
    }
}

/// Directories with this prefix that a list does not mention.
fn unlisted(directory: &Path, prefix: &str, listed: &[Value]) -> Vec<Value> {
    let listed: HashSet<String> = listed.iter().filter_map(|item| item["folder"].as_str()).map(str::to_uppercase).collect();
    let mut names: Vec<String> = fs::read_dir(directory)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with(prefix) && !listed.contains(&name.to_uppercase()))
        .collect();
    names.sort();
    names.into_iter().map(|name| json!({"folder": name})).collect()
}

fn read_shelf(directory: &Path, item: Value) -> Result<Shelf> {
    let path = directory.join(directory_name(&item)?);
    let about: Value = fs::read(path.join("folder.json")).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or(json!({}));
    let entries: Vec<Entry> = read_items(&path)?
        .into_iter()
        .filter_map(|item| match item {
            Item::Game(entry) => Some(entry),
            Item::Folder(_) => None,
        })
        .collect();
    Ok(Shelf {
        name: about["name"].as_str().unwrap_or("").to_owned(),
        // The editor drops our note when saving a folder; its games keep theirs.
        ours: about.get(TAG).is_some() || entries.iter().any(|entry| entry.tag.is_some()),
        path,
        item,
        entries,
    })
}

/// What a menu or folder holds. A run that was interrupted can leave lists that
/// are out of date: entries may already have moved, or not be listed yet.
fn read_items(directory: &Path) -> Result<Vec<Item>> {
    let listed = read_list(directory)?;
    let mut items = Vec::new();
    for item in &listed {
        let name = directory_name(item)?;
        if !directory.join(name).is_dir() {
            continue;
        }
        items.push(if name.starts_with("FOLDER") { Item::Folder(read_shelf(directory, item.clone())?) } else { Item::Game(Entry::read(directory, item)?) });
    }
    for item in unlisted(directory, "GAME", &listed) {
        items.extend(Entry::read(directory, &item).ok().filter(|entry| entry.tag.is_some()).map(Item::Game));
    }
    for item in unlisted(directory, "FOLDER", &listed) {
        items.extend(read_shelf(directory, item).ok().filter(|shelf| shelf.ours).map(Item::Folder));
    }
    Ok(items)
}

/// One game in its final place.
struct Target<'a> {
    row: &'a Row,
    rom_key: String,
    rom_file: String,
    folder: String,
    path: PathBuf,
    /// The entry it replaces, possibly somewhere else.
    previous: Option<Entry>,
}

struct TargetFolder<'a> {
    path: PathBuf,
    item: Value,
    name: String,
    planned: String,
    games: Vec<Target<'a>>,
    /// Entries this run does not manage.
    others: Vec<Entry>,
}

struct TargetMenu<'a> {
    path: PathBuf,
    lineup: Lineup,
    others: Vec<Item>,
    folders: Vec<TargetFolder<'a>>,
    loose: Vec<Target<'a>>,
}

/// Unused directory names, so nothing on the drive is ever overwritten.
struct Names {
    used: HashMap<PathBuf, HashSet<String>>,
}

impl Names {
    fn next(&mut self, parent: &Path, prefix: &str, digits: usize) -> PathBuf {
        let used = self.used.entry(parent.to_owned()).or_insert_with(|| {
            fs::read_dir(parent).into_iter().flatten().flatten().map(|entry| entry.file_name().to_string_lossy().to_uppercase()).collect()
        });
        let name = (0..).map(|number| format!("{prefix}{number:0digits$}")).find(|name| used.insert(name.clone())).unwrap();
        parent.join(name)
    }
}

/// Existing entries by content, handed out once each.
struct Claims {
    entries: Vec<Option<Entry>>,
    by_place: HashMap<(String, String), Vec<usize>>,
    by_rom: HashMap<String, Vec<usize>>,
}

impl Claims {
    fn new(entries: Vec<Entry>) -> Self {
        let mut claims = Self { entries: Vec::new(), by_place: HashMap::new(), by_rom: HashMap::new() };
        for entry in entries {
            let tag = entry.tag.clone().expect("only tagged entries are claimed");
            claims.by_place.entry((tag.rom.clone(), tag.folder)).or_default().push(claims.entries.len());
            claims.by_rom.entry(tag.rom).or_default().push(claims.entries.len());
            claims.entries.push(Some(entry));
        }
        claims
    }
    fn same_place(&mut self, rom: &str, folder: &str) -> Option<Entry> {
        let candidates = self.by_place.get(&(rom.to_owned(), folder.to_owned()))?;
        candidates.iter().find_map(|index| self.entries[*index].take())
    }
    fn anywhere(&mut self, rom: &str) -> Option<Entry> {
        self.by_rom.get(rom)?.iter().find_map(|index| self.entries[*index].take())
    }
}

/// Bring the library in line with the plan.
pub fn apply(rows: &[Row], options: &Options, progress: Progress<'_>) -> Result<Report> {
    let library = options.usb.join("library");
    ensure!(
        m2_publish::source_library::enabled(&library),
        "{} does not contain a prepared library",
        options.usb.display()
    );
    // Reject an impossible arrangement before converting anything.
    menu::arrange(rows, options.limit)?;
    let mut report = Report::default();
    let included: Vec<usize> = rows.iter().enumerate().filter(|(_, row)| row.include).map(|(index, _)| index).collect();
    ensure!(!included.is_empty(), "Every game in the plan is set to \"no\"");
    let wanted: Vec<Wanted> = included
        .iter()
        .map(|&index| Wanted { path: options.games.join(&rows[index].file), title: rows[index].title.clone(), region: rows[index].region.clone() })
        .collect();
    let mut pool = Pool::open(&library)?;
    let mut roms: HashMap<usize, (String, String)> = HashMap::new();
    let mut unread = false;
    for (&index, stored) in included.iter().zip(pool.add(&wanted, options.bios.as_ref(), options.audio_bitrate, progress)?) {
        match stored {
            Ok(stored) => drop(roms.insert(index, stored)),
            Err(failure) => {
                unread |= failure.unread;
                report.problems.push((rows[index].file.clone(), format!("{:#}", failure.error)));
            }
        }
    }
    if roms.is_empty() {
        let (file, reason) = &report.problems[0];
        bail!("None of the games in the plan could be used, so nothing was changed. The first one is {file}: {reason}");
    }
    let usable: Vec<Row> = rows
        .iter()
        .enumerate()
        .map(|(index, row)| Row { include: row.include && roms.contains_key(&index), ..row.clone() })
        .collect();
    let menus = menu::arrange(&usable, options.limit)?;

    progress(Event::Step("Arranging the menus"));
    let (mut targets, leftover) = lay_out(&library, &usable, &menus, &roms)?;
    // With an unplugged games drive, every game would seem to have left the plan.
    let removing = options.remove_missing && !unread;
    report.removal_skipped = options.remove_missing && unread && !leftover.is_empty();
    if !removing {
        keep_leftovers(&mut targets, &leftover);
    }
    report.leftover = leftover.iter().map(Entry::title).collect();
    check_limits(&targets)?;
    let genres = Genres::open(&library, rows)?;

    // From here on the library changes. Lists are written last, so a run that
    // is interrupted can simply be repeated.
    move_entries(&mut targets, &mut report)?;
    let games: Vec<&Target<'_>> = targets.iter().flat_map(|menu| menu.folders.iter().flat_map(|folder| &folder.games).chain(&menu.loose)).collect();
    let (total, done) = (games.len(), AtomicUsize::new(0));
    let written: Vec<Result<Written>> = games
        .par_iter()
        .map(|target| {
            let written = write_game(target, options, &genres).with_context(|| format!("Write {}", target.row.title));
            let done = done.fetch_add(1, Ordering::Relaxed) + 1;
            progress(Event::Game { done, total, title: &target.row.title, doing: "Prepared" });
            written
        })
        .collect();
    let mut finished: HashMap<PathBuf, Value> = HashMap::new();
    for (target, written) in games.iter().zip(written) {
        let written = written?;
        match (&target.previous, written.changed) {
            (None, _) => report.added += 1,
            (Some(_), true) => report.updated += 1,
            (Some(_), false) => report.unchanged += 1,
        }
        if let Some(problem) = written.problem {
            report.problems.push((target.row.title.clone(), problem));
        }
        if written.placeholder && !report.without_art.contains(&target.row.title) {
            report.without_art.push(target.row.title.clone());
        }
        finished.insert(target.path.clone(), written.game);
    }

    progress(Event::Step("Writing the menus"));
    for menu in &targets {
        for folder in &menu.folders {
            write_folder(folder, options, &finished)?;
            report.folders.push((menu.lineup, Some(folder.name.clone()), folder.games.len() + folder.others.len()));
        }
        write_menu(menu, &finished)?;
        let loose = menu.loose.len() + menu.others.iter().filter(|item| matches!(item, Item::Game(_))).count();
        if loose > 0 {
            report.folders.push((menu.lineup, None, loose));
        }
    }
    if removing {
        for entry in &leftover {
            remove(&library, entry)?;
            report.removed += 1;
        }
        report.leftover.clear();
    }
    if !unread {
        pool.tidy(&files_in_use(&targets))?;
    }
    remove_empty_folders(&library, &targets)?;
    m2_publish::source_library::metadata_changed(&library).context("Update the console's fonts")?;
    progress(Event::Step("Checking the finished library"));
    let faults = crate::check::library(&library)?;
    ensure!(faults.is_empty(), "The library did not pass its final check:\n{}", faults.join("\n"));
    Ok(report)
}

type Layout<'a> = (Vec<TargetMenu<'a>>, Vec<Entry>);

/// Decide where everything goes without changing the drive.
fn lay_out<'a>(library: &Path, rows: &'a [Row], menus: &[Menu], roms: &HashMap<usize, (String, String)>) -> Result<Layout<'a>> {
    let mut names = Names { used: HashMap::new() };
    let mut tagged = Vec::new();
    let mut targets: Vec<TargetMenu<'a>> = Vec::new();
    let mut shelves: Vec<Vec<Shelf>> = Vec::new();
    for menu in menus {
        let path = library.join(menu.lineup.directory());
        let (mut others, mut ours) = (Vec::new(), Vec::new());
        for item in read_items(&path)? {
            match item {
                Item::Game(entry) if entry.tag.is_some() => tagged.push(entry),
                Item::Folder(mut shelf) if shelf.ours => {
                    let (mine, kept) = std::mem::take(&mut shelf.entries).into_iter().partition(|entry| entry.tag.is_some());
                    shelf.entries = kept;
                    let mine: Vec<Entry> = mine;
                    tagged.extend(mine);
                    ours.push(shelf);
                }
                other => others.push(other),
            }
        }
        targets.push(TargetMenu { path, lineup: menu.lineup, others, folders: Vec::new(), loose: Vec::new() });
        shelves.push(ours);
    }
    for ((menu, target), mut shelves) in menus.iter().zip(&mut targets).zip(shelves) {
        for folder in &menu.folders {
            // Reuse the directory of the same menu folder, keeping its art.
            let shelf = shelves.iter().position(|shelf| shelf.name == folder.name).map(|index| shelves.remove(index));
            target.folders.push(match shelf {
                Some(shelf) => TargetFolder {
                    path: shelf.path, item: shelf.item, name: folder.name.clone(), planned: folder.planned.clone(),
                    games: Vec::new(), others: shelf.entries,
                },
                None => {
                    let path = names.next(&target.path, "FOLDER", 2);
                    TargetFolder {
                        item: json!({"folder": path.file_name().unwrap().to_string_lossy()}),
                        path, name: folder.name.clone(), planned: folder.planned.clone(), games: Vec::new(), others: Vec::new(),
                    }
                }
            });
        }
        // Folders of ours the plan dropped stay only for games it does not manage.
        for shelf in shelves.into_iter().filter(|shelf| !shelf.entries.is_empty()) {
            target.others.push(Item::Folder(shelf));
        }
    }

    // First match entries that stay in the same planned folder, then anything
    // else with the same contents, so moving a game does not disturb a copy.
    struct Wish {
        menu: usize,
        folder: Option<usize>,
        row: usize,
        planned: String,
        previous: Option<Entry>,
    }
    let mut wishes = Vec::new();
    for (index, menu) in menus.iter().enumerate() {
        for (number, folder) in menu.folders.iter().enumerate() {
            wishes.extend(folder.games.iter().map(|&row| Wish { menu: index, folder: Some(number), row, planned: folder.planned.clone(), previous: None }));
        }
        wishes.extend(menu.loose.iter().map(|&row| Wish { menu: index, folder: None, row, planned: String::new(), previous: None }));
    }
    let mut claims = Claims::new(tagged);
    for wish in &mut wishes {
        wish.previous = claims.same_place(&roms[&wish.row].0, &wish.planned);
    }
    for wish in wishes.iter_mut().filter(|wish| wish.previous.is_none()) {
        wish.previous = claims.anywhere(&roms[&wish.row].0);
    }
    for wish in wishes {
        let menu = &mut targets[wish.menu];
        let parent = wish.folder.map_or(menu.path.clone(), |folder| menu.folders[folder].path.clone());
        let path = match &wish.previous {
            Some(entry) if entry.path.parent() == Some(&parent) => entry.path.clone(),
            _ => names.next(&parent, "GAME", 3),
        };
        let (rom_key, rom_file) = roms[&wish.row].clone();
        let target = Target { row: &rows[wish.row], rom_key, rom_file, folder: wish.planned, path, previous: wish.previous };
        match wish.folder {
            Some(folder) => menu.folders[folder].games.push(target),
            None => menu.loose.push(target),
        }
    }
    Ok((targets, claims.entries.into_iter().flatten().collect()))
}

/// Entries no longer in the plan stay where they are until asked to go.
fn keep_leftovers(targets: &mut [TargetMenu<'_>], leftover: &[Entry]) {
    for entry in leftover {
        for menu in targets.iter_mut() {
            if entry.path.parent() == Some(&menu.path) {
                menu.others.push(Item::Game(entry.clone()));
            } else if let Some(folder) = menu.folders.iter_mut().find(|folder| entry.path.parent() == Some(&folder.path)) {
                folder.others.push(entry.clone());
            } else if entry.path.starts_with(&menu.path) {
                let parent = entry.path.parent().unwrap();
                let shelf = menu.others.iter_mut().find_map(|item| match item {
                    Item::Folder(shelf) if shelf.path == parent => Some(shelf),
                    _ => None,
                });
                match shelf {
                    Some(shelf) => shelf.entries.push(entry.clone()),
                    None => {
                        let about: Value = fs::read(parent.join("folder.json")).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or(json!({}));
                        menu.others.push(Item::Folder(Shelf {
                            path: parent.to_owned(),
                            item: json!({"folder": parent.file_name().unwrap().to_string_lossy()}),
                            name: about["name"].as_str().unwrap_or("").to_owned(),
                            ours: true,
                            entries: vec![entry.clone()],
                        }));
                    }
                }
            }
        }
    }
}

fn check_limits(targets: &[TargetMenu<'_>]) -> Result<()> {
    const HELP: &str = "Some of these are not in your plan any more. Run again and choose to remove them, or remove a few in the editor";
    for menu in targets {
        let total = menu.others.len() + menu.folders.len() + menu.loose.len();
        ensure!(total <= MENU_LIMIT, "The {} menu would have {total} entries, but the console shows at most {MENU_LIMIT}. {HELP}.", menu.lineup.label());
        for folder in &menu.folders {
            let total = folder.games.len() + folder.others.len();
            ensure!(total <= FOLDER_LIMIT, "\"{}\" would hold {total} games, but a folder can hold {FOLDER_LIMIT}. {HELP}.", folder.name);
        }
    }
    Ok(())
}

fn move_entries(targets: &mut [TargetMenu<'_>], report: &mut Report) -> Result<()> {
    for menu in targets {
        fs::create_dir_all(&menu.path)?;
        for folder in &mut menu.folders {
            fs::create_dir_all(&folder.path)?;
        }
        for target in menu.folders.iter_mut().flat_map(|folder| &mut folder.games).chain(&mut menu.loose) {
            match &target.previous {
                Some(entry) if entry.path != target.path => {
                    fs::rename(&entry.path, &target.path)
                        .with_context(|| format!("Move {} to {}", entry.path.display(), target.path.display()))?;
                    report.moved += 1;
                }
                Some(_) => {}
                None => fs::create_dir(&target.path).with_context(|| format!("Create {}", target.path.display()))?,
            }
        }
    }
    Ok(())
}

/// The editor's numbered genre list, extended with any new names in the plan.
struct Genres(Vec<String>);

impl Genres {
    fn open(library: &Path, rows: &[Row]) -> Result<Self> {
        let path = library.join("settings_games.json");
        let mut settings: Value = match fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes).with_context(|| format!("{} is damaged", path.display()))?,
            Err(_) => json!({
                "genres": ["Shooter", "Action", "Fighter", "Sport", "Puzzle", "Racing", "RPG", "Simulation", "Adventure", "ETC."],
                "alpha_exclusions": ["The", "A", "An"]
            }),
        };
        let before = settings.clone();
        let mut genres: Vec<String> = settings["genres"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect();
        for genre in rows.iter().filter(|row| row.include).map(|row| &row.genre).filter(|genre| !genre.is_empty()) {
            if !genres.iter().any(|known| known.eq_ignore_ascii_case(genre)) {
                genres.push(genre.clone());
            }
        }
        ensure!(genres.len() <= 100, "The plan uses more than 100 different genres");
        settings["genres"] = json!(genres);
        if settings != before || !path.exists() {
            identity::atomic_write_json(&path, &settings).map_err(anyhow::Error::msg)?;
        }
        Ok(Self(genres))
    }
    fn number(&self, genre: &str) -> Option<usize> {
        self.0.iter().position(|known| known.eq_ignore_ascii_case(genre)).map(|index| index + 1)
    }
}

/// Banner drawn beside the title: card, disc and region each have their own.
fn titlebar(kind: Kind, region: &str) -> u32 {
    match (kind, region) {
        (Kind::HuCard, "us") => 9,
        (Kind::HuCard | Kind::SuperGrafx, _) => 4,
        (Kind::ArcadeCd, _) => 11,
        (_, "us") => 10,
        (Kind::Cd, _) => 7,
        (Kind::SuperCd, _) => 8,
    }
}

fn describe(target: &Target<'_>, tag: &Tag, genres: &Genres) -> Result<Value> {
    let row = target.row;
    let mut game = match &target.previous {
        Some(entry) => entry.game.clone(),
        None => {
            let identity = identity::new_game_identity();
            json!({
                "game_id": identity.game_id,
                "native_region_tag": identity.native_region_tag,
                "display": {"demo_time": 6000},
                "emulator": {"EmuOfsX": 0, "EmuOfsY": 0, "ScreenMode": 0},
                "rom": {"preamp": 0.0},
                "rom_alt": {},
                "cover": "cover.png",
            })
        }
    };
    let machine = json!([row.kind.arch(), row.kind.system_card(), row.region]);
    let previous = json!([game["rom"]["arch"], game["rom"]["tg16cd_systemcard"], game["rom"]["country"]]);
    if machine != previous {
        // Only when the type changes, so a banner chosen in the editor stays.
        game["display"]["titlebar"] = json!(titlebar(row.kind, &row.region));
    }
    let japanese = if row.japanese_title.is_empty() { &row.title } else { &row.japanese_title };
    let display = &mut game["display"];
    display["name"] = json!(japanese);
    display["tname"] = json!(japanese);
    display["name_eng"] = json!(row.title);
    display["players"] = json!(row.players);
    display["csize"] = json!(row.kind as u32);
    display["ccolor"] = json!(row.case as u32);
    let rom = &mut game["rom"];
    rom["arch"] = json!(row.kind.arch());
    rom["country"] = json!(row.region);
    rom["rom"] = json!(target.rom_file);
    match row.kind.system_card() {
        Some(card) => rom["tg16cd_systemcard"] = json!(card),
        None => drop(rom.as_object_mut().map(|rom| rom.remove("tg16cd_systemcard"))),
    }
    game["cover_size"] = if row.case == Case::Wide { json!({"width": 280, "height": 240, "originX": 140, "originY": 120}) } else { Value::Null };
    game["genre"] = json!(genres.number(&row.genre));
    game[TAG] = serde_json::to_value(tag)?;
    m2_publish::parameters::validate_game(&game).map_err(anyhow::Error::msg)?;
    Ok(game)
}

struct Written {
    game: Value,
    changed: bool,
    placeholder: bool,
    problem: Option<String>,
}

/// Identifies the picture file, so unchanged art is not processed again.
fn art_source(path: &Path) -> String {
    let info = fs::metadata(path).ok();
    let changed = info.as_ref().and_then(|info| info.modified().ok()).and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok());
    format!("{}|{}|{}", path.display(), info.map_or(0, |info| info.len()), changed.map_or(0, |time| time.as_secs()))
}

fn png(image: image::RgbaImage) -> Result<Vec<u8>> {
    let mut bytes = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(image).write_to(&mut bytes, image::ImageFormat::Png)?;
    Ok(bytes.into_inner())
}

struct Art {
    written: bool,
    /// False if someone has replaced it since, for example in the editor.
    ours: bool,
}

/// Replace a cover unless someone has changed it since we wrote it.
fn write_art(directory: &Path, tag: &mut Tag, from: String, make: impl FnOnce() -> Result<image::RgbaImage>) -> Result<Art> {
    let path = directory.join("cover.png");
    let current = fs::read(&path).ok().map(|bytes| digest(&bytes));
    let ours = current.is_none() || current.as_deref() == Some(&tag.art);
    if !ours || (current.is_some() && tag.art_from == from) {
        return Ok(Art { written: false, ours });
    }
    let bytes = png(make()?)?;
    tag.art = digest(&bytes);
    tag.art_from = from;
    atomic_write(&path, &bytes).map_err(anyhow::Error::msg)?;
    Ok(Art { written: true, ours })
}

fn write_game(target: &Target<'_>, options: &Options, genres: &Genres) -> Result<Written> {
    let row = target.row;
    let mut tag = target.previous.as_ref().and_then(|entry| entry.tag.clone()).unwrap_or_default();
    (tag.rom, tag.folder, tag.released) = (target.rom_key.clone(), target.folder.clone(), row.released.clone());
    let width = row.case.art_width();
    let (mut picture, mut problem) = (None, None);
    if !row.cover.is_empty() {
        let path = options.games.join(&row.cover);
        match covers::open(&path) {
            Ok(image) => picture = Some((path, image)),
            Err(error) => problem = Some(format!("cover not used: {error:#}")),
        }
    }
    let from = match &picture {
        Some((path, _)) => format!("{}|{width}", art_source(path)),
        None => format!("title|{}|{}|{width}", row.title, row.kind.label()),
    };
    let art = write_art(&target.path, &mut tag, from, || match picture {
        Some((_, image)) => Ok(covers::fit(&image, width, covers::SIZE)),
        None => covers::placeholder(&row.title, row.kind, width, covers::SIZE),
    })?;
    let game = describe(target, &tag, genres)?;
    let previous = target.previous.as_ref().map(|entry| &entry.game);
    let changed = previous != Some(&game);
    if changed {
        identity::atomic_write_json(&target.path.join("game.json"), &game).map_err(anyhow::Error::msg)?;
    }
    let reshaped = previous.is_some_and(|old| old["display"]["ccolor"] != game["display"]["ccolor"]);
    if art.written || reshaped || !target.path.join("runtime/assets.json").is_file() {
        prepare_entry_assets(&target.path)?;
    }
    let placeholder = art.ours && tag.art_from.starts_with("title|");
    Ok(Written { game, changed: changed || art.written, placeholder, problem })
}

/// A picture for the folder: `folder.png` inside it, or one with its name.
fn folder_picture(games: &Path, planned: &str) -> Option<PathBuf> {
    [planned.to_owned(), planned.replace(" - ", "/")]
        .into_iter()
        .flat_map(|name| [format!("{name}/folder"), format!("{name}/_folder"), name])
        .find_map(|name| PICTURES.iter().map(|extension| games.join(format!("{name}.{extension}"))).find(|path| path.is_file()))
}

fn write_folder(folder: &TargetFolder<'_>, options: &Options, finished: &HashMap<PathBuf, Value>) -> Result<()> {
    let file = folder.path.join("folder.json");
    let previous: Value = fs::read(&file).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or(json!({}));
    let mut tag = Tag::of(&previous).unwrap_or_default();
    tag.folder = folder.planned.clone();
    let mut members: Vec<&Path> = folder.games.iter().map(|game| game.path.as_path()).collect();
    members.extend(folder.others.iter().map(|entry| entry.path.as_path()));
    let picture = folder_picture(&options.games, &folder.planned);
    let from = match &picture {
        Some(path) => art_source(path),
        None => members.iter().take(4).map(|path| finished.get(*path).and_then(Tag::of).map_or_else(|| path.display().to_string(), |tag| tag.art)).collect::<Vec<_>>().join("|"),
    };
    let art = write_art(&folder.path, &mut tag, from, || match &picture {
        Some(path) => Ok(covers::fit(&covers::open(path)?, covers::SIZE, covers::SIZE)),
        None => {
            let tiles = members.iter().take(4).filter_map(|path| covers::open(&path.join("cover.png")).ok()).map(|image| covers::fit(&image, covers::SIZE, covers::SIZE));
            Ok(covers::mosaic(&tiles.collect::<Vec<_>>()))
        }
    })
    .with_context(|| format!("Folder art for {}", folder.name))?;
    let mut about = previous.clone();
    about["name"] = json!(folder.name);
    about[TAG] = serde_json::to_value(&tag)?;
    if about != previous {
        identity::atomic_write_json(&file, &about).map_err(anyhow::Error::msg)?;
    }
    if art.written || !folder.path.join("runtime/assets.json").is_file() {
        prepare_entry_assets(&folder.path)?;
    }
    let mut cards: Vec<Card<'_>> = folder.games.iter().map(|game| Card::of_target(game, finished)).collect();
    cards.extend(folder.others.iter().map(Card::of_entry));
    write_list(&folder.path, cards)
}

fn write_menu(menu: &TargetMenu<'_>, finished: &HashMap<PathBuf, Value>) -> Result<()> {
    // The plan decides what comes first; anything else follows it.
    let mut cards: Vec<Card<'_>> = menu.folders.iter().map(|folder| Card { item: folder.item.clone(), game: None, chosen: None }).collect();
    cards.extend(menu.loose.iter().map(|game| Card::of_target(game, finished)));
    for item in &menu.others {
        match item {
            Item::Game(entry) => cards.push(Card::of_entry(entry)),
            Item::Folder(shelf) => {
                cards.push(Card { item: shelf.item.clone(), game: None, chosen: None });
                if shelf.ours {
                    write_list(&shelf.path, shelf.entries.iter().map(Card::of_entry).collect())?;
                }
            }
        }
    }
    write_list(&menu.path, cards)
}

/// One card in a menu, with what is needed to sort it.
struct Card<'a> {
    item: Value,
    /// Not present for folders, which keep their place in every order.
    game: Option<&'a Value>,
    chosen: Option<u32>,
}

impl<'a> Card<'a> {
    fn of_target(target: &Target<'_>, finished: &'a HashMap<PathBuf, Value>) -> Self {
        let item = target.previous.as_ref().map_or(json!({}), |entry| entry.item.clone());
        let mut card = Self { item, game: finished.get(&target.path), chosen: target.row.order };
        card.item["folder"] = json!(target.path.file_name().unwrap().to_string_lossy());
        card
    }
    fn of_entry(entry: &'a Entry) -> Self {
        Self { item: entry.item.clone(), game: Some(&entry.game), chosen: None }
    }
}

/// Write a game list with the ranks behind the console's sort button.
fn write_list(directory: &Path, cards: Vec<Card<'_>>) -> Result<()> {
    let title = |card: usize| {
        let display = &cards[card].game.unwrap_or(&Value::Null)["display"];
        sort_key(display["name_eng"].as_str().filter(|name| !name.is_empty()).or(display["name"].as_str()).unwrap_or(""))
    };
    let number = |card: usize, field: &str| cards[card].game.and_then(|game| game.pointer(field)).and_then(Value::as_u64).unwrap_or(0);
    let last = |text: String| if text.is_empty() { "~".to_owned() } else { text };
    let chosen = |card: usize| cards[card].chosen.unwrap_or(u32::MAX);
    let released = |card: usize| last(cards[card].game.and_then(Tag::of).map(|tag| tag.released).unwrap_or_default());
    let games: Vec<usize> = (0..cards.len()).filter(|&card| cards[card].game.is_some()).collect();
    let sorted = |key: &dyn Fn(usize) -> (u64, String, String)| {
        let mut order = games.clone();
        order.sort_by_cached_key(|&card| (key(card), card));
        order
    };
    let orders: BTreeMap<&str, Vec<usize>> = BTreeMap::from([
        ("sor_name", sorted(&|card| (chosen(card).into(), title(card), String::new()))),
        ("sor_date", sorted(&|card| (chosen(card).into(), released(card), title(card)))),
        ("sor_genr", sorted(&|card| (number(card, "/genre").wrapping_sub(1), title(card), String::new()))),
        ("sor_pnum", sorted(&|card| (number(card, "/display/players"), title(card), String::new()))),
        ("sor_demo", games.clone()),
    ]);
    let mut list: Vec<Value> = cards.iter().map(|card| card.item.clone()).collect();
    for (field, order) in orders {
        // Folders keep their position; games fill the remaining ones in order.
        for (position, item) in list.iter_mut().enumerate() {
            item[field] = json!(position);
        }
        for (&position, &card) in games.iter().zip(&order) {
            list[card][field] = json!(position);
        }
    }
    let list = Value::Array(list);
    let path = directory.join("gamelist.json");
    if fs::read(&path).ok().and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok()).as_ref() != Some(&list) {
        identity::atomic_write_json(&path, &list).map_err(anyhow::Error::msg)?;
    }
    Ok(())
}

/// Take a game out of the library. Save data is set aside, never deleted.
fn remove(library: &Path, entry: &Entry) -> Result<()> {
    if entry.has_saves() {
        let id: String = entry.game["game_id"].as_str().unwrap_or("").chars().take(8).collect();
        let name: String = entry.title().chars().filter(|c| c.is_ascii_alphanumeric() || *c == ' ').take(40).collect();
        let kept = library.join(REMOVED);
        fs::create_dir_all(&kept)?;
        let place = (1..).map(|number| kept.join(format!("{} {id} {number}", name.trim()))).find(|path| !path.exists()).unwrap();
        fs::rename(&entry.path, &place).with_context(|| format!("Set aside {}", entry.path.display()))
    } else {
        fs::remove_dir_all(&entry.path).with_context(|| format!("Remove {}", entry.path.display()))
    }
}

/// Stored files the finished menus refer to.
fn files_in_use(targets: &[TargetMenu<'_>]) -> HashSet<String> {
    let mut files = HashSet::new();
    let mut entries: Vec<&Entry> = Vec::new();
    for menu in targets {
        files.extend(menu.folders.iter().flat_map(|folder| &folder.games).chain(&menu.loose).map(|game| game.rom_file.clone()));
        entries.extend(menu.folders.iter().flat_map(|folder| &folder.others));
        for item in &menu.others {
            match item {
                Item::Game(entry) => entries.push(entry),
                Item::Folder(shelf) => entries.extend(&shelf.entries),
            }
        }
    }
    let named = entries.iter().filter_map(|entry| entry.game["rom"]["rom"].as_str());
    files.extend(named.filter_map(|file| m2_publish::rom_store::console_name(file).ok()));
    files
}

fn holds_files(directory: &Path) -> bool {
    fs::read_dir(directory).into_iter().flatten().flatten().any(|entry| !entry.path().is_dir() || holds_files(&entry.path()))
}

/// Delete folders of ours that are no longer in a menu and hold no games.
fn remove_empty_folders(library: &Path, targets: &[TargetMenu<'_>]) -> Result<()> {
    for menu in targets {
        let listed: HashSet<String> = read_list(&menu.path)?.iter().filter_map(|item| item["folder"].as_str().map(str::to_owned)).collect();
        for entry in fs::read_dir(library.join(menu.lineup.directory()))? {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if !name.starts_with("FOLDER") || listed.contains(&name) || !entry.file_type()?.is_dir() {
                continue;
            }
            let about: Option<Value> = fs::read(entry.path().join("folder.json")).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok());
            let holds_games = fs::read_dir(entry.path())?.flatten().any(|inside| inside.path().join("game.json").exists());
            let ours = about.is_some_and(|about| about.get(TAG).is_some());
            if (ours && !holds_games) || !holds_files(&entry.path()) {
                fs::remove_dir_all(entry.path())?;
            }
        }
    }
    Ok(())
}
