//! Choosing between several versions of the same game.
use crate::{
    facts::{Facts, Status},
    names::{key, Language, Region},
    scan::Source,
};
use anyhow::{bail, ensure, Result};
use std::{cmp::Reverse, collections::HashMap};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Version {
    /// Officially in English.
    English,
    /// Translated into English by fans.
    Translated,
    Japanese,
}

/// Which version to keep, best first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Preference(pub [Version; 3]);

impl Default for Preference {
    fn default() -> Self {
        Self([Version::English, Version::Translated, Version::Japanese])
    }
}

impl std::str::FromStr for Preference {
    type Err = anyhow::Error;
    /// For example `translated,english,japanese`. Versions left out go last.
    fn from_str(text: &str) -> Result<Self> {
        let mut order = Vec::new();
        for word in text.split(',').map(|word| word.trim().to_lowercase()) {
            let version = match word.as_str() {
                "english" | "usa" | "us" => Version::English,
                "translated" | "translation" | "translations" | "fan" => Version::Translated,
                "japanese" | "japan" | "jp" => Version::Japanese,
                _ => bail!("Unknown version '{word}'; use english, translated and japanese"),
            };
            ensure!(!order.contains(&version), "'{word}' is listed twice");
            order.push(version);
        }
        order.extend(Self::default().0.into_iter().filter(|version| !order.contains(version)).collect::<Vec<_>>());
        Ok(Self([order[0], order[1], order[2]]))
    }
}

/// Copies that are worse than any other version of the game.
const AVOID: [&str; 5] = ["bad dump", "overdump", "pirate copy", "demo", "translated into another language"];

/// Lower is better.
fn rank(source: &Source, facts: &Facts, preference: &Preference) -> impl Ord {
    let name = &source.name;
    let status = source.fact.map_or(Status::Works, |fact| facts.games[fact].status_of(name.region.is_western()));
    let version = match name.language {
        Language::English => Some(Version::English),
        Language::Translated => Some(Version::Translated),
        Language::Japanese => Some(Version::Japanese),
        Language::Unknown => None,
    };
    let language = version.and_then(|version| preference.0.iter().position(|other| *other == version)).unwrap_or(3);
    let region = [Region::Usa, Region::World, Region::Europe, Region::Japan].iter().position(|r| *r == name.region).unwrap_or(4);
    (
        name.faults.iter().any(|fault| AVOID.contains(fault)),
        status >= Status::Partial,
        language,
        name.faults.len(),
        name.rerelease,
        !name.verified,
        Reverse(name.revision.clone()),
        region,
        source.path.as_os_str().len(),
        source.path.clone(),
    )
}

/// For every source, the position of the version to use instead of it, if any.
pub fn better_versions(sources: &[Source], facts: &Facts, preference: &Preference) -> Vec<Option<usize>> {
    let mut groups: HashMap<(bool, Result<usize, String>), Vec<usize>> = HashMap::new();
    for (index, source) in sources.iter().enumerate() {
        let game = source.fact.ok_or_else(|| key(&source.name.title));
        groups.entry((source.is_cd(), game)).or_default().push(index);
    }
    let mut better = vec![None; sources.len()];
    for group in groups.values() {
        let best = *group.iter().min_by_key(|index| rank(&sources[**index], facts, preference)).unwrap();
        for &index in group.iter().filter(|index| **index != best) {
            better[index] = Some(best);
        }
    }
    better
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{names::parse, scan::Format};

    fn sources(names: &[&str]) -> Vec<Source> {
        names
            .iter()
            .map(|name| {
                let is_cd = name.ends_with(".cue");
                let parsed = parse(name.rsplit_once('.').unwrap().0);
                Source {
                    path: name.into(),
                    format: if is_cd { Format::Cue } else { Format::HuCard },
                    fact: Facts::bundled().find(is_cd, &parsed.title),
                    name: parsed,
                    menu: vec![],
                    own_folder: None,
                    changes: vec![],
                }
            })
            .collect()
    }
    fn kept<'a>(names: &[&'a str], preference: &str) -> Vec<&'a str> {
        let better = better_versions(&sources(names), Facts::bundled(), &preference.parse().unwrap());
        names.iter().zip(better).filter(|(_, better)| better.is_none()).map(|(name, _)| *name).collect()
    }

    #[test]
    fn english_comes_first_even_under_another_title() {
        let names = ["Gunhed (Japan).pce", "Blazing Lazers (USA).pce", "Gunhed (Japan) [b1].pce"];
        assert_eq!(kept(&names, "english,translated,japanese"), ["Blazing Lazers (USA).pce"]);
        assert_eq!(kept(&names, "japanese"), ["Gunhed (Japan).pce"]);
    }

    #[test]
    fn fan_translations_beat_japanese_and_can_be_put_first() {
        let names = ["Ys IV - The Dawn of Ys (Japan).cue", "Ys IV - The Dawn of Ys (Japan) [T-En by A v1.0].cue", "Ys IV - The Dawn of Ys (Japan) [T-En by A v1.01].cue"];
        assert_eq!(kept(&names, "english"), [names[2]]);
        assert_eq!(kept(&names, "japanese"), [names[0]]);
        let names = ["Dungeon Explorer (USA).pce", "Dungeon Explorer (Japan) [T-En by B].pce"];
        assert_eq!(kept(&names, "english"), [names[0]]);
        assert_eq!(kept(&names, "translated,english"), [names[1]]);
    }

    #[test]
    fn translations_are_matched_with_originals_under_other_titles() {
        for (original, translation) in [
            ("Akumajou Dracula X - Chi no Rondo (Japan).cue", "Castlevania - Rondo of Blood (Japan) [T-En by A v1.1].cue"),
            ("Snatcher CD-ROMantic (Japan).cue", "Snatcher (English).cue"),
            ("Ginga Ojousama Densetsu Yuna (Japan).cue", "Galaxy Fraulein Yuna [T-En by B].cue"),
            ("Legend of Xanadu - Kaze no Densetsu Xanadu (Japan).cue", "Legend of Xanadu, The (Japan) [T-En by C].cue"),
            ("Cosmic Fantasy - Bouken Shounen Yuu (Japan).cue", "Cosmic Fantasy (Japan) [T-En by D].cue"),
            ("Ninja Ryuukenden (Japan).pce", "Ninja Gaiden (Japan) [T-En by E].pce"),
            ("Jaseiken Necromancer (Japan).pce", "Necromancer (Japan) (T-En).pce"),
        ] {
            assert_eq!(kept(&[original, translation], "english"), [translation]);
            assert_eq!(kept(&[original, translation], "japanese"), [original]);
        }
    }

    #[test]
    fn good_final_releases_beat_other_copies() {
        for (names, best) in [
            (["R-Type (USA).pce", "R-Type (USA) (Beta).pce"], 0),
            (["Game (Japan).pce", "Game (Japan) (Rev 1).pce"], 1),
            (["Game (USA) (Virtual Console).pce", "Game (USA).pce"], 1),
            (["Game (J) [!].pce", "Game (J).pce"], 0),
            (["Game (USA) [b1].pce", "Game (Japan).pce"], 1),
            (["Game (Japan) (En).pce", "Game (Japan).pce"], 0),
        ] {
            assert_eq!(kept(&names, "english"), [names[best]]);
        }
    }

    #[test]
    fn a_release_that_works_beats_one_that_does_not() {
        let names = ["Jack Nicklaus' Turbo Golf (USA).pce", "Jack Nicklaus' Greatest 18 Holes of Major Championship Golf (Japan) (En).pce"];
        assert_eq!(kept(&names, "english"), [names[1]]);
        let names = ["Populous (Japan).pce", "Populous (Japan) [T-En by C].pce"]; // Neither works.
        assert_eq!(kept(&names, "english"), [names[1]]);
    }

    #[test]
    fn different_games_are_all_kept() {
        let names = ["Neutopia (USA).pce", "Neutopia II (USA).pce", "R-Type (USA).pce", "R-Type Complete CD (Japan).cue", "My Homebrew.pce"];
        assert_eq!(kept(&names, "english"), names);
    }

    #[test]
    fn preferences_are_read_and_completed() {
        assert_eq!("fan, usa".parse::<Preference>().unwrap().0, [Version::Translated, Version::English, Version::Japanese]);
        assert!("klingon".parse::<Preference>().is_err());
        assert!("english,usa".parse::<Preference>().is_err());
    }
}
