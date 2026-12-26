//! The plan: one row per game, saved as a CSV file that opens in any
//! spreadsheet so everything can be reviewed and changed before importing.
use crate::{
    choose::{better_versions, Preference},
    covers, dates,
    facts::{Facts, Kind, Status},
    names::{order_prefix, sort_key, Language, Region},
    scan::{Found, Source},
};
use anyhow::{bail, ensure, Context, Result};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
};

/// The console has two menus, switched with its own button.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Lineup {
    PcEngine,
    TurboGrafx,
}

impl Lineup {
    pub const BOTH: [Lineup; 2] = [Lineup::PcEngine, Lineup::TurboGrafx];
    pub fn label(self) -> &'static str {
        ["PC Engine", "TurboGrafx-16"][self as usize]
    }
    /// Directory in the library.
    pub fn directory(self) -> &'static str {
        ["jp", "us"][self as usize]
    }
    pub fn from_label(text: &str) -> Option<Self> {
        match text.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase().as_str() {
            "pcengine" | "pce" | "jp" => Some(Self::PcEngine),
            "turbografx16" | "turbografx" | "tg16" | "us" => Some(Self::TurboGrafx),
            _ => None,
        }
    }
}

/// Outer case drawn around the art.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Case {
    Black,
    White,
    Wide,
    SuperGrafx,
}

impl Case {
    const ALL: [Case; 4] = [Case::Black, Case::White, Case::Wide, Case::SuperGrafx];
    pub fn label(self) -> &'static str {
        ["black", "white", "wide", "SuperGrafx"][self as usize]
    }
    pub fn art_width(self) -> u32 {
        if self == Case::Wide { 280 } else { covers::SIZE }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub include: bool,
    pub lineup: Lineup,
    /// Menu folders to appear in; none means the main menu itself.
    pub folders: Vec<String>,
    /// Position within the folder; games without one follow alphabetically.
    pub order: Option<u32>,
    pub title: String,
    /// Shown when the console is set to Japanese; empty to use `title`.
    pub japanese_title: String,
    pub kind: Kind,
    pub players: u32,
    pub genre: String,
    pub released: String,
    /// `us` or `jp`: what the game is told about the machine it runs on.
    pub region: String,
    pub case: Case,
    /// Relative to the games folder, or absolute. Empty for a placeholder.
    pub cover: String,
    pub notes: String,
    /// Relative to the games folder. Identifies the game; not to be edited.
    pub file: String,
    /// What `include` was when the program last proposed it.
    pub suggested: bool,
}

#[derive(Clone, Debug)]
pub struct Settings {
    /// Keep only the preferred version of each game.
    pub best_version_only: bool,
    pub preference: Preference,
    pub default_lineup: Lineup,
    /// Extra places to look for art.
    pub cover_folders: Vec<PathBuf>,
}

impl Default for Settings {
    fn default() -> Self {
        Self { best_version_only: false, preference: Preference::default(), default_lineup: Lineup::PcEngine, cover_folders: Vec::new() }
    }
}

const COLUMNS: [&str; 16] = [
    "Include", "Menu", "Folder", "Order", "Title", "Japanese title", "Type", "Players", "Genre", "Released", "Region",
    "Case", "Cover", "Notes", "File", "Suggested",
];

/// Forward slashes keep plans usable on any computer.
pub(crate) fn portable(path: &Path) -> String {
    path.iter().map(|part| part.to_string_lossy()).collect::<Vec<_>>().join("/")
}

/// The first folder may name a menu; the rest form one menu folder, because
/// the console has a single level of folders.
fn place(menu: &[String], default: Lineup) -> (Lineup, Option<String>) {
    let (lineup, rest) = match menu.first().and_then(|first| Lineup::from_label(order_prefix(first).map_or(first, |(_, name)| name))) {
        Some(lineup) => (lineup, &menu[1..]),
        None => (default, menu),
    };
    (lineup, (!rest.is_empty()).then(|| rest.join(" - ")))
}

/// Folders named after a genre say what is in them.
fn genre_of_folder(folder: &str) -> &'static str {
    let folder = folder.to_lowercase();
    [
        ("shoot", "Shooter"), ("shmup", "Shooter"), ("rpg", "RPG"), ("role", "RPG"), ("fight", "Fighter"), ("sport", "Sport"),
        ("puzzle", "Puzzle"), ("racing", "Racing"), ("driving", "Racing"), ("platform", "Action"), ("action", "Action"),
        ("adventure", "Adventure"), ("strategy", "Simulation"), ("simulat", "Simulation"),
    ]
    .into_iter()
    .find(|(word, _)| folder.contains(word))
    .map_or("", |(_, genre)| genre)
}

fn kind_of(source: &Source, facts: &Facts) -> (Kind, bool) {
    let listed = source.fact.map(|fact| facts.games[fact].kind);
    if source.is_supergrafx() {
        (Kind::SuperGrafx, true)
    } else if source.is_cd() {
        // The Super System Card runs ordinary CD-ROM2 games as well.
        (listed.unwrap_or(Kind::SuperCd), listed.is_some())
    } else {
        (listed.unwrap_or(Kind::HuCard), true)
    }
}

pub fn draft(root: &Path, found: &Found, facts: &Facts, settings: &Settings) -> Result<Vec<Row>> {
    let better = if settings.best_version_only {
        better_versions(&found.games, facts, &settings.preference)
    } else {
        vec![None; found.games.len()]
    };
    let own_art = covers::Index::new(found.pictures.iter().cloned());
    let libraries = settings.cover_folders.iter().map(|folder| covers::Index::read(folder)).collect::<Result<Vec<_>>>()?;
    let ordered = numbered_folders(&found.games);
    let mut rows: Vec<Row> = found
        .games
        .iter()
        .zip(&better)
        .map(|(source, better)| {
            let fact = source.fact.map(|fact| &facts.games[fact]);
            let (kind, certain) = kind_of(source, facts);
            let (lineup, folder) = place(&source.menu, settings.default_lineup);
            let american = match source.name.region {
                Region::Unknown => lineup == Lineup::TurboGrafx,
                region => region.is_western(),
            };
            let (mut title, mut order) = (source.name.title.clone(), None);
            if ordered.contains(&source.menu) {
                if let Some((number, rest)) = order_prefix(&source.name.title) {
                    (order, title) = (Some(number), rest.to_owned());
                }
            }
            let mut notes: Vec<String> = Vec::new();
            let mut include = better.is_none();
            if let Some(better) = better {
                notes.push(format!("using {} instead", portable(&found.games[*better].path)));
            }
            if let Some((fact, status)) = fact.map(|fact| (fact, fact.status_of(american))).filter(|(_, status)| *status != Status::Works) {
                include &= status == Status::Minor;
                let effect = match status {
                    Status::Fails => "does not work on the console",
                    Status::Partial => "cannot be played properly on the console",
                    _ => "small fault on the console",
                };
                notes.push(format!("{effect}: {}", fact.note));
            }
            if source.name.language == Language::Translated {
                notes.push("fan translation".into());
            }
            notes.extend(source.name.faults.iter().map(|fault| fault.to_string()));
            notes.extend(source.changes.iter().map(|change| change.to_string()));
            if !certain {
                notes.push("CD type not known; if the game asks for an Arcade Card, change Type".into());
            }
            let unsupported = m2_publish::fonts::unsupported_characters(&title).unwrap_or_default();
            if !unsupported.is_empty() {
                title.retain(|c| !unsupported.contains(&c));
                notes.push("removed characters the menu cannot show".into());
            }
            let released = fact.map_or("", |fact| {
                let (first, second) = if american { (&fact.america, &fact.japan) } else { (&fact.japan, &fact.america) };
                if first.is_empty() { second } else { first }
            });
            let cover = covers::beside(source, &found.pictures)
                .or_else(|| own_art.find(source, facts).map(Path::to_path_buf))
                .map(|picture| portable(&picture))
                .or_else(|| libraries.iter().find_map(|library| library.find(source, facts)).map(|path| path.to_string_lossy().into_owned()));
            Row {
                include,
                lineup,
                genre: fact.map(|fact| fact.genre.clone()).filter(|genre| !genre.is_empty())
                    .unwrap_or_else(|| genre_of_folder(folder.as_deref().unwrap_or("")).to_owned()),
                folders: folder.into_iter().collect(),
                order,
                title: if title.trim().is_empty() { source.stem() } else { title },
                japanese_title: String::new(),
                kind,
                players: fact.and_then(|fact| fact.players).unwrap_or(1),
                released: released.to_owned(),
                region: if american { "us" } else { "jp" }.into(),
                case: if kind == Kind::SuperGrafx { Case::SuperGrafx } else { Case::Black },
                cover: cover.unwrap_or_default(),
                notes: notes.join("; "),
                file: portable(&source.path),
                suggested: include,
            }
        })
        .collect();
    group_loose_games(&mut rows);
    rows.sort_by_cached_key(|row| {
        let folder = row.folders.first().cloned().unwrap_or_default();
        (row.lineup, folder_order(&folder), row.order.unwrap_or(u32::MAX), sort_key(&row.title), row.file.clone())
    });
    ensure!(!rows.is_empty(), "No games found in {}", root.display());
    Ok(rows)
}

/// Bring an edited plan up to date with the games folder. Everything the user
/// changed stays; `rows` is a fresh draft of the same folder.
pub fn merge(edited: Vec<Row>, rows: Vec<Row>) -> Vec<Row> {
    let name = |file: &str| file.rsplit('/').next().unwrap_or(file).to_owned();
    let present: HashSet<String> = rows.iter().map(|row| row.file.clone()).collect();
    let mut known: HashMap<String, Row> = HashMap::new();
    let mut moved: HashMap<String, Option<Row>> = HashMap::new();
    for row in edited {
        if present.contains(&row.file) {
            known.insert(row.file.clone(), row);
        } else {
            // A file with this name may turn up in another folder. Two of them
            // cannot be told apart, so neither is assumed.
            moved.entry(name(&row.file)).and_modify(|other| *other = None).or_insert(Some(row));
        }
    }
    rows.into_iter()
        .map(|new| {
            let (old, is_moved) = match known.remove(&new.file) {
                Some(old) => (old, false),
                None => match moved.remove(&name(&new.file)).flatten() {
                    Some(old) => (old, true),
                    None => return new,
                },
            };
            Row {
                // Follow new suggestions unless the last one was overruled.
                include: if old.include == old.suggested { new.include } else { old.include },
                suggested: new.suggested,
                notes: new.notes,
                cover: if old.cover.is_empty() || is_moved { new.cover } else { old.cover },
                // Moving a file is how folders are normally chosen.
                lineup: if is_moved { new.lineup } else { old.lineup },
                folders: if is_moved { new.folders } else { old.folders },
                file: new.file,
                ..old
            }
        })
        .collect()
}

/// Folders in which every game is numbered, so the numbers mean an order.
fn numbered_folders(sources: &[Source]) -> HashSet<Vec<String>> {
    let mut folders: HashMap<&Vec<String>, (usize, usize)> = HashMap::new();
    for source in sources {
        let (all, numbered) = folders.entry(&source.menu).or_default();
        *all += 1;
        *numbered += usize::from(order_prefix(&source.name.title).is_some());
    }
    folders.into_iter().filter(|(_, (all, numbered))| *all > 1 && all == numbered).map(|(menu, _)| menu.clone()).collect()
}

/// A few games can sit on the main menu, but a whole collection cannot.
fn group_loose_games(rows: &mut [Row]) {
    const LOOSE: usize = 20;
    for lineup in Lineup::BOTH {
        let mine = |row: &&mut Row| row.lineup == lineup;
        let folders: HashSet<String> = rows.iter().filter(|row| row.lineup == lineup).flat_map(|row| row.folders.clone()).collect();
        let loose = rows.iter().filter(|row| row.lineup == lineup && row.folders.is_empty() && row.include).count();
        if loose > LOOSE || loose + folders.len() > crate::menu::MENU_LIMIT {
            for row in rows.iter_mut().filter(mine).filter(|row| row.folders.is_empty()) {
                row.folders = vec![row.kind.label().to_owned()];
            }
        }
    }
}

/// Numbered folders first, then alphabetical.
pub(crate) fn folder_order(folder: &str) -> (u32, String) {
    match order_prefix(folder) {
        Some((number, name)) => (number, sort_key(name)),
        None => (u32::MAX, sort_key(folder)),
    }
}

pub fn write(path: &Path, rows: &[Row]) -> Result<()> {
    let mut bytes = "\u{feff}".as_bytes().to_vec(); // Lets Excel recognise UTF-8.
    let mut writer = csv::WriterBuilder::new().terminator(csv::Terminator::CRLF).from_writer(&mut bytes);
    writer.write_record(COLUMNS)?;
    for row in rows {
        writer.write_record([
            if row.include { "yes" } else { "no" },
            row.lineup.label(),
            &row.folders.join("; "),
            &row.order.map(|order| order.to_string()).unwrap_or_default(),
            &row.title,
            &row.japanese_title,
            row.kind.label(),
            &row.players.to_string(),
            &row.genre,
            &row.released,
            &row.region,
            row.case.label(),
            &row.cover,
            &row.notes,
            &row.file,
            if row.suggested { "yes" } else { "no" },
        ])?;
    }
    writer.flush()?;
    drop(writer);
    fs::write(path, bytes).with_context(|| format!("Save {} (close it if it is open in another program)", path.display()))
}

/// Spreadsheets may re-save the file in another encoding or with semicolons.
fn decode(bytes: &[u8]) -> String {
    if let Some(wide) = bytes.strip_prefix(&[0xff, 0xfe]) {
        let units: Vec<u16> = wide.chunks_exact(2).map(|pair| u16::from_le_bytes([pair[0], pair[1]])).collect();
        return String::from_utf16_lossy(&units);
    }
    match std::str::from_utf8(bytes) {
        Ok(text) => text.trim_start_matches('\u{feff}').to_owned(),
        Err(_) => bytes.iter().map(|byte| char::from(*byte)).collect(),
    }
}

pub fn read(path: &Path) -> Result<Vec<Row>> {
    let bytes = fs::read(path).with_context(|| format!("Open plan {}", path.display()))?;
    parse(&decode(&bytes)).with_context(|| format!("Plan {}", path.display()))
}

fn parse(text: &str) -> Result<Vec<Row>> {
    let heading = text.lines().next().unwrap_or("");
    let delimiter = [b',', b';', b'\t'].into_iter().max_by_key(|mark| heading.bytes().filter(|byte| byte == mark).count()).unwrap();
    let mut reader = csv::ReaderBuilder::new().delimiter(delimiter).flexible(true).from_reader(text.as_bytes());
    let columns: BTreeMap<String, usize> =
        reader.headers()?.iter().enumerate().map(|(index, name)| (name.trim().to_lowercase(), index)).collect();
    for required in ["Include", "Folder", "Title", "Type", "File"] {
        ensure!(columns.contains_key(&required.to_lowercase()), "the \"{required}\" column is missing");
    }
    let mut rows = Vec::new();
    for (index, record) in reader.records().enumerate() {
        let record = record?;
        let line = index + 2;
        let cell = |name: &str| columns.get(&name.to_lowercase()).and_then(|column| record.get(*column)).unwrap_or("").trim().to_owned();
        if cell("File").is_empty() && cell("Title").is_empty() {
            continue; // Blank lines left behind by editing.
        }
        let fail = |column: &str, help: &str| format!("row {line} ({}): {column} is \"{}\"; use {help}", cell("Title"), cell(column));
        let include = match cell("Include").to_lowercase().as_str() {
            "yes" | "y" | "true" | "1" | "x" | "ja" | "oui" | "si" => true,
            "no" | "n" | "false" | "0" | "" | "nein" | "non" => false,
            _ => bail!(fail("Include", "yes or no")),
        };
        let kind = Kind::from_label(&cell("Type"))
            .with_context(|| fail("Type", "HuCard, SuperGrafx, CD-ROM2, Super CD-ROM2 or Arcade CD-ROM2"))?;
        let title = cell("Title");
        ensure!(!title.is_empty() || !include, "row {line}: the title is empty");
        let missing = m2_publish::fonts::unsupported_characters(&(title.clone() + &cell("Japanese title") + &cell("Folder")))?;
        ensure!(missing.is_empty() || !include, "row {line} ({title}): the menu cannot show {missing:?}");
        rows.push(Row {
            include,
            lineup: match cell("Menu").as_str() {
                "" => Lineup::PcEngine,
                text => Lineup::from_label(text).with_context(|| fail("Menu", "PC Engine or TurboGrafx-16"))?,
            },
            folders: cell("Folder").split(';').map(str::trim).filter(|name| !name.is_empty()).map(str::to_owned).collect(),
            order: match cell("Order").as_str() {
                "" => None,
                text => Some(text.parse().ok().with_context(|| fail("Order", "a whole number, or leave it empty"))?),
            },
            title,
            japanese_title: cell("Japanese title"),
            kind,
            players: match cell("Players").as_str() {
                "" => 1,
                text => text.parse().ok().filter(|players| (1..=5).contains(players)).with_context(|| fail("Players", "1 to 5"))?,
            },
            genre: cell("Genre"),
            released: cell("Released"),
            region: match cell("Region").to_lowercase().as_str() {
                "us" | "usa" => "us".into(),
                "jp" | "japan" | "" => "jp".into(),
                _ => bail!(fail("Region", "us or jp")),
            },
            case: match cell("Case").to_lowercase().as_str() {
                "" => if kind == Kind::SuperGrafx { Case::SuperGrafx } else { Case::Black },
                text => Case::ALL.into_iter().find(|case| case.label().to_lowercase() == text)
                    .with_context(|| fail("Case", "black, white, wide or SuperGrafx"))?,
            },
            cover: cell("Cover"),
            notes: cell("Notes"),
            file: cell("File"),
            suggested: match cell("Suggested").to_lowercase().as_str() {
                "yes" => true,
                "no" => false,
                _ => include,
            },
        });
    }
    ensure!(!rows.is_empty(), "it lists no games");
    let day_first = dates::day_first(rows.iter().map(|row| row.released.as_str()));
    rows.iter_mut().for_each(|row| row.released = dates::restore(&row.released, day_first));
    Ok(rows)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn row(title: &str, folders: &[&str]) -> Row {
        Row {
            include: true, lineup: Lineup::PcEngine, folders: folders.iter().map(|name| name.to_string()).collect(), order: None,
            title: title.into(), japanese_title: String::new(), kind: Kind::HuCard, players: 1, genre: String::new(),
            released: String::new(), region: "jp".into(), case: Case::Black, cover: String::new(), notes: String::new(),
            file: format!("{title}.pce"), suggested: true,
        }
    }

    #[test]
    fn plans_survive_saving_and_spreadsheet_conversions() {
        let mut rows = vec![row("Bonk's \"Big\" Adventure, The", &["Favourites", "Platformers"]), row("1943 Kai", &[])];
        rows[0].japanese_title = "ＰＣ原人".into();
        rows[0].order = Some(3);
        rows[1].include = false;
        let file = tempfile::NamedTempFile::new().unwrap();
        write(file.path(), &rows).unwrap();
        assert_eq!(read(file.path()).unwrap(), rows);
        let text = decode(&fs::read(file.path()).unwrap());
        // Unicode text from Excel is UTF-16 with tabs; other locales use semicolons.
        let tabs = "Include\tFolder\tTitle\tType\tFile\r\nYES\tShooters\tR-Type\thucard\tR-Type.pce\r\n\t\t\t\t\r\n";
        let wide: Vec<u8> = [0xff, 0xfe].into_iter().chain(tabs.encode_utf16().flat_map(u16::to_le_bytes)).collect();
        assert_eq!(parse(&decode(&wide)).unwrap()[0].title, "R-Type");
        assert_eq!(parse("Include;Folder;Title;Type;File\nno;;Caf\u{e9};HuCard;a.pce\n").unwrap()[0].title, "Café");
        let dates = parse("Include,Folder,Title,Type,Released,File\nyes,,A,HuCard,Apr-90,a.pce\nyes,,B,HuCard,7/14/1989,b.pce\n").unwrap();
        assert_eq!((dates[0].released.as_str(), dates[1].released.as_str()), ("1990-04", "1989-07-14"));
        assert!(text.starts_with("Include,Menu,Folder"));
    }

    #[test]
    fn updating_a_plan_keeps_edits_and_adds_new_games() {
        let mut old = vec![row("Edited", &["A"]), row("Swapped", &["A"]), row("Kept off", &["A"]), row("Moved", &["A"]), row("Gone", &["A"])];
        old[0].title = "My name for it".into();
        old[0].folders = vec!["Mine".into()];
        old[2].include = false; // Overruled by hand.
        old[3].file = "Old folder/Moved.pce".into();
        old[3].players = 5;
        let mut new = vec![row("Edited", &["A"]), row("Swapped", &["A"]), row("Kept off", &["A"]), row("Moved", &["B"]), row("Added", &["A"])];
        new[0].cover = "Edited.png".into();
        (new[1].include, new[1].suggested) = (false, false); // A better version turned up.
        new[3].file = "New folder/Moved.pce".into();
        let merged = merge(old, new);
        assert_eq!(merged.len(), 5);
        assert_eq!((merged[0].title.as_str(), merged[0].cover.as_str(), &merged[0].folders[..]), ("My name for it", "Edited.png", &["Mine".to_owned()][..]));
        assert!(!merged[1].include && !merged[2].include);
        assert_eq!((merged[3].players, merged[3].file.as_str(), &merged[3].folders[..]), (5, "New folder/Moved.pce", &["B".to_owned()][..]));
        assert_eq!(merged[4].title, "Added");
    }

    #[test]
    fn mistakes_name_the_row_and_the_choices() {
        let plan = |cells: &str| format!("Include,Folder,Title,Type,Players,File\n{cells}\n");
        for (cells, expected) in [
            ("maybe,A,Game,HuCard,1,g.pce", "yes or no"),
            ("yes,A,Game,Cassette,1,g.pce", "Super CD-ROM2"),
            ("yes,A,Game,HuCard,9,g.pce", "1 to 5"),
            ("yes,A,,HuCard,1,g.pce", "title is empty"),
            ("yes,A,Game 𠮷,HuCard,1,g.pce", "cannot show"),
        ] {
            let error = format!("{:#}", parse(&plan(cells)).unwrap_err());
            assert!(error.contains("row 2") && error.contains(expected), "{error}");
        }
        assert!(parse("Title\nGame\n").unwrap_err().to_string().contains("\"Include\" column"));
    }

    #[test]
    fn folders_choose_the_menu_and_join_into_one_level() {
        let place = |names: &[&str]| place(&names.iter().map(|name| name.to_string()).collect::<Vec<_>>(), Lineup::PcEngine);
        assert_eq!(place(&["Shooters"]), (Lineup::PcEngine, Some("Shooters".into())));
        assert_eq!(place(&["TurboGrafx-16", "Shooters"]), (Lineup::TurboGrafx, Some("Shooters".into())));
        assert_eq!(place(&["2. TG16"]), (Lineup::TurboGrafx, None));
        assert_eq!(place(&["CD", "RPG"]), (Lineup::PcEngine, Some("CD - RPG".into())));
        assert_eq!(place(&[]), (Lineup::PcEngine, None));
        assert!(folder_order("2 - Zebra") < folder_order("10 - Apple") && folder_order("10 - Apple") < folder_order("Apple"));
    }

    #[test]
    fn a_loose_collection_is_grouped_but_a_few_games_are_not() {
        let mut few: Vec<Row> = (0..20).map(|n| row(&format!("Game {n}"), &[])).collect();
        group_loose_games(&mut few);
        assert!(few.iter().all(|row| row.folders.is_empty()));
        let mut many: Vec<Row> = (0..21).map(|n| row(&format!("Game {n}"), &[])).collect();
        many.push(row("Placed", &["Mine"]));
        group_loose_games(&mut many);
        assert_eq!(many[0].folders, ["HuCard"]);
        assert_eq!(many[21].folders, ["Mine"]);
    }
}
