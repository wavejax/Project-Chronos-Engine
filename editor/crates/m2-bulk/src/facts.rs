//! Release dates, genres, player counts and known problems of released games.
//! `data/README.md` lists the sources.
use crate::names::key;
use std::{collections::HashMap, sync::OnceLock};

/// The machine a game needs, in the order the menu numbers them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    HuCard,
    SuperGrafx,
    Cd,
    SuperCd,
    ArcadeCd,
}

impl Kind {
    pub const ALL: [Kind; 5] = [Kind::HuCard, Kind::SuperGrafx, Kind::Cd, Kind::SuperCd, Kind::ArcadeCd];

    pub fn label(self) -> &'static str {
        ["HuCard", "SuperGrafx", "CD-ROM2", "Super CD-ROM2", "Arcade CD-ROM2"][self as usize]
    }
    /// Accepts the label in any case, with or without spaces and hyphens.
    pub fn from_label(text: &str) -> Option<Self> {
        let squeeze = |text: &str| text.replace('²', "2").chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase();
        let wanted = squeeze(text);
        Self::ALL.into_iter().find(|kind| {
            let label = squeeze(kind.label());
            wanted == label || wanted == label.trim_end_matches("rom2")
        })
    }
    pub fn is_cd(self) -> bool {
        self >= Kind::Cd
    }
    pub fn arch(self) -> &'static str {
        match self {
            Kind::HuCard => "tg16",
            Kind::SuperGrafx => "sgx",
            _ => "tg16cd",
        }
    }
    pub fn system_card(self) -> Option<&'static str> {
        match self {
            Kind::SuperCd => Some("super"),
            Kind::ArcadeCd => Some("arcade"),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Status {
    Works,
    /// Playable with visible or audible faults.
    Minor,
    /// Starts, but cannot be played properly.
    Partial,
    Fails,
}

#[derive(Debug)]
pub struct Fact {
    pub kind: Kind,
    pub title: String,
    pub aliases: Vec<String>,
    /// `YYYY`, `YYYY-MM` or `YYYY-MM-DD`; empty if it was not released there.
    pub japan: String,
    pub america: String,
    pub genre: String,
    pub players: Option<u32>,
    pub status: Status,
    /// `us` or `jp` if only that release has the problem.
    pub only: String,
    pub note: String,
}

impl Fact {
    /// How well the American or Japanese release runs on the console.
    pub fn status_of(&self, american: bool) -> Status {
        if self.only.is_empty() || (self.only == "us") == american { self.status } else { Status::Works }
    }
}

pub struct Facts {
    pub games: Vec<Fact>,
    index: HashMap<(bool, String), usize>,
    /// Titles without their subtitle; none if several games share one.
    short: HashMap<(bool, String), Option<usize>>,
    hucards: HashMap<u32, String>,
}

impl Facts {
    pub fn bundled() -> &'static Facts {
        static FACTS: OnceLock<Facts> = OnceLock::new();
        FACTS.get_or_init(|| Self::read(include_str!("../data/games.csv"), include_str!("../data/hucards.csv")))
    }

    fn read(games: &str, hucards: &str) -> Self {
        let mut facts = Facts { games: Vec::new(), index: HashMap::new(), short: HashMap::new(), hucards: HashMap::new() };
        for record in csv::Reader::from_reader(games.as_bytes()).records() {
            let record = record.expect("bundled game table");
            let text = |column: usize| record.get(column).unwrap_or("").to_owned();
            let kind = match &record[0] {
                "hucard" => Kind::HuCard,
                "sgx" => Kind::SuperGrafx,
                "cd" => Kind::Cd,
                "scd" => Kind::SuperCd,
                "acd" => Kind::ArcadeCd,
                other => panic!("bundled game table: unknown kind {other}"),
            };
            let (status, only) = record[7].split_once(':').unwrap_or((&record[7], ""));
            let fact = Fact {
                kind,
                title: text(1),
                aliases: record[2].split('|').filter(|name| !name.is_empty()).map(str::to_owned).collect(),
                japan: text(3),
                america: text(4),
                genre: text(5),
                players: record[6].parse().ok(),
                status: match status {
                    "minor" => Status::Minor,
                    "partial" => Status::Partial,
                    "fails" => Status::Fails,
                    _ => Status::Works,
                },
                only: only.to_owned(),
                note: text(8),
            };
            for name in std::iter::once(&fact.title).chain(&fact.aliases) {
                facts.index.entry((kind.is_cd(), key(name))).or_insert(facts.games.len());
                if let Some((main, _)) = name.replace(": ", " - ").split_once(" - ") {
                    let game = facts.games.len();
                    let entry = facts.short.entry((kind.is_cd(), key(main))).or_insert(Some(game));
                    if *entry != Some(game) {
                        *entry = None;
                    }
                }
            }
            facts.games.push(fact);
        }
        for record in csv::Reader::from_reader(hucards.as_bytes()).records() {
            let record = record.expect("bundled HuCard table");
            let crc = u32::from_str_radix(&record[0], 16).expect("bundled HuCard checksum");
            facts.hucards.entry(crc).or_insert_with(|| record[1].to_owned());
        }
        facts
    }

    /// Position of a title in `games`. Subtitles may be missing on either side or
    /// differ, as translations often have their own. Only whole segments are
    /// dropped, so "II" never matches the first game.
    pub fn find(&self, is_cd: bool, title: &str) -> Option<usize> {
        let title = title.replace(": ", " - ");
        let segments: Vec<&str> = title.split(" - ").collect();
        let keys: Vec<(bool, String)> = (1..=segments.len()).rev().map(|count| (is_cd, key(&segments[..count].join(" - ")))).collect();
        let listed = keys.iter().find_map(|key| self.index.get(key).copied());
        listed.or_else(|| keys.iter().find_map(|key| self.short.get(key).copied().flatten()))
    }

    /// Collection name of a known HuCard dump.
    pub fn hucard(&self, crc32: u32) -> Option<&str> {
        self.hucards.get(&crc32).map(String::as_str)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn regional_titles_lead_to_the_same_game() {
        let facts = Facts::bundled();
        for (is_cd, a, b) in [
            (false, "Blazing Lazers", "Gunhed"),
            (false, "J.J. & Jeff", "Kato-chan Ken-chan"),
            (false, "Bonk's Adventure", "PC Genjin - Pithecanthropus Computerurus"),
            (false, "The Legendary Axe", "Makyou Densetsu"),
            (true, "Lords of Thunder", "Winds of Thunder"),
            (true, "Ys Book I & II", "Ys I & II"),
            (true, "Akumajou Dracula X", "Akumajou Dracula X - Chi no Rondo"),
            (true, "Castlevania - Rondo of Blood", "Akumajou Dracula X - Chi no Rondo"),
            (true, "Akumajou Dracula X - Rondo of Blood", "Akumajou Dracula X - Chi no Rondo"),
            (true, "Snatcher", "Snatcher CD-ROMantic"),
            (true, "Art of Fighting", "Ryuuko no Ken"),
            (true, "Far East of Eden II - Manji Maru", "Tengai Makyou II - Manjimaru"),
            (false, "Ninja Gaiden", "Ninja Ryuukenden"),
        ] {
            assert!(facts.find(is_cd, a).is_some(), "{a}");
            assert_eq!(facts.find(is_cd, a), facts.find(is_cd, b), "{a} / {b}");
        }
    }

    #[test]
    fn sequels_and_card_and_cd_versions_stay_apart() {
        let facts = Facts::bundled();
        for (a, b) in [
            ((false, "The Legendary Axe"), (false, "The Legendary Axe II")),
            ((true, "Super Darius"), (true, "Super Darius II")),
            ((true, "Burai - Yatsudama no Yuushi Densetsu"), (true, "Burai II - Yami Koutei no Gyakushuu")),
            ((true, "Legend of Xanadu - Kaze no Densetsu Xanadu"), (true, "Legend of Xanadu - Kaze no Densetsu Xanadu II")),
            ((false, "Neutopia"), (false, "Neutopia II")),
            ((false, "R-Type"), (true, "R-Type Complete CD")),
        ] {
            let (a, b) = (facts.find(a.0, a.1).unwrap(), facts.find(b.0, b.1).unwrap());
            assert_ne!(a, b, "{} / {}", facts.games[a].title, facts.games[b].title);
        }
    }

    #[test]
    fn the_bundled_table_has_clean_and_distinct_titles() {
        let mut seen = HashMap::new();
        for game in &Facts::bundled().games {
            for name in std::iter::once(&game.title).chain(&game.aliases) {
                assert!(!name.is_empty() && !name.contains(['|', '=', '[', ']', '{', '}', '<', '>']), "{name}");
            }
            if let Some(other) = seen.insert((game.kind.is_cd(), key(&game.title)), &game.title) {
                panic!("{} and {other} are listed separately", game.title);
            }
        }
    }

    #[test]
    fn a_shared_main_title_is_not_guessed() {
        let facts = Facts::bundled();
        assert_eq!(facts.find(true, "Cosmic Fantasy 4"), None); // Two discs sold separately.
        assert_eq!(facts.find(true, "Cosmic Fantasy 4 - Part 1"), None);
        assert_ne!(facts.find(true, "Snatcher CD-ROMantic - Pilot Disk"), facts.find(true, "Snatcher"));
        assert!(facts.find(true, "Cosmic Fantasy 4 - Ginga Shounen Densetsu - Totsunyuu-hen").is_some());
    }

    #[test]
    fn machines_dates_and_problems_are_known() {
        let facts = Facts::bundled();
        let game = |is_cd, title| &facts.games[facts.find(is_cd, title).unwrap()];
        assert_eq!(game(false, "Daimakaimura").kind, Kind::SuperGrafx);
        assert_eq!(game(true, "Akumajou Dracula X - Chi no Rondo").kind, Kind::SuperCd);
        for title in ["Garou Densetsu Special", "Linda^3", "Ginga Fukei Densetsu Sapphire", "Sapphire", "Ryuuko no Ken", "Private Eye Dol", "Madou Monogatari I - Honoo no Sotsuenji"] {
            assert_eq!(game(true, title).kind, Kind::ArcadeCd, "{title}"); // Would not start with another card.
        }
        assert_eq!(game(false, "Blazing Lazers").genre, "Shooter");
        assert_eq!(game(false, "Populous").status, Status::Fails);
        assert_eq!(game(true, "Popful Mail").status, Status::Partial);
        assert_eq!(game(false, "Bonk's Adventure").status, Status::Works);
        assert!(facts.games.iter().filter(|game| game.status >= Status::Partial).count() >= 20);
    }

    #[test]
    fn labels_survive_editing_by_hand() {
        for kind in Kind::ALL {
            assert_eq!(Kind::from_label(kind.label()), Some(kind));
        }
        assert_eq!(Kind::from_label("super cd-rom²"), Some(Kind::SuperCd));
        assert_eq!(Kind::from_label("Super CD"), Some(Kind::SuperCd));
        assert_eq!(Kind::from_label("cd"), Some(Kind::Cd));
        assert_eq!(Kind::from_label("hu card"), Some(Kind::HuCard));
        assert_eq!(Kind::from_label("cartridge"), None);
    }
}
