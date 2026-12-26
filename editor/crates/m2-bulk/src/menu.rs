//! Arranging games into menus the console can show: at most 50 entries on a
//! main menu, and 49 games beside the Back card in a folder.
use crate::{
    names::{order_prefix, sort_key},
    plan::{folder_order, Lineup, Row},
};
use anyhow::{ensure, Result};
use std::collections::{BTreeMap, BTreeSet, HashMap};

pub const MENU_LIMIT: usize = 50;
pub const FOLDER_LIMIT: usize = 49;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Folder {
    /// Shown on the console.
    pub name: String,
    /// Folder name in the plan; several menu folders share it after a split.
    pub planned: String,
    /// Positions in the plan.
    pub games: Vec<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Menu {
    pub lineup: Lineup,
    pub folders: Vec<Folder>,
    pub loose: Vec<usize>,
}

/// `#` for digits and symbols, otherwise the title's first letter.
fn initial(title: &str) -> String {
    match sort_key(title).chars().next() {
        Some(c) if c.is_alphabetic() => c.to_uppercase().collect(),
        _ => "#".into(),
    }
}

/// Split an oversized folder between letters where possible, evenly otherwise.
fn split(name: &str, games: Vec<usize>, rows: &[Row], limit: usize) -> Vec<(String, Vec<usize>)> {
    if games.len() <= limit {
        return vec![(name.to_owned(), games)];
    }
    if games.iter().any(|&game| rows[game].order.is_some()) {
        // A chosen order matters more than letters.
        let parts = games.len().div_ceil(limit);
        let size = games.len().div_ceil(parts);
        return games.chunks(size).enumerate().map(|(index, part)| (format!("{name} {}", index + 1), part.to_vec())).collect();
    }
    let mut letters: Vec<(String, Vec<usize>)> = Vec::new();
    for game in games.iter().copied() {
        let letter = initial(&rows[game].title);
        match letters.last_mut().filter(|(last, _)| *last == letter) {
            Some((_, list)) => list.push(game),
            None => letters.push((letter, vec![game])),
        }
    }
    // Aim for equal parts so the last folder is not left with one game.
    let target = games.len().div_ceil(games.len().div_ceil(limit));
    let mut parts: Vec<(String, String, Vec<usize>)> = Vec::new();
    for (letter, list) in letters {
        if list.len() > limit {
            let size = list.len().div_ceil(list.len().div_ceil(limit));
            for (index, part) in list.chunks(size).enumerate() {
                let label = format!("{letter} {}", index + 1);
                parts.push((label.clone(), label, part.to_vec()));
            }
            continue;
        }
        match parts.last_mut() {
            Some((first, last, current))
                if !first.contains(' ')
                    && current.len() + list.len() <= limit
                    && (current.len() + list.len() <= target || current.len() < target / 2) =>
            {
                *last = letter;
                current.extend(list);
            }
            _ => parts.push((letter.clone(), letter, list)),
        }
    }
    parts
        .into_iter()
        .map(|(first, last, games)| (if first == last { format!("{name} {first}") } else { format!("{name} {first}-{last}") }, games))
        .collect()
}

/// Fill every part completely, for collections that letters would spread over
/// more folders than the menu has room for.
fn pack(name: &str, games: Vec<usize>, rows: &[Row], limit: usize) -> Vec<(String, Vec<usize>)> {
    if games.len() <= limit {
        return vec![(name.to_owned(), games)];
    }
    let label = |part: &[usize]| format!("{}-{}", initial(&rows[part[0]].title), initial(&rows[part[part.len() - 1]].title));
    games.chunks(limit).enumerate().map(|(index, part)| (format!("{name} {} {}", index + 1, label(part)), part.to_vec())).collect()
}

/// `limit` is the most games to put in one folder.
pub fn arrange(rows: &[Row], limit: usize) -> Result<Vec<Menu>> {
    ensure!((1..=FOLDER_LIMIT).contains(&limit), "A folder can hold 1 to {FOLDER_LIMIT} games");
    Lineup::BOTH
        .into_iter()
        .map(|lineup| arrange_menu(rows, lineup, limit, split).or_else(|_| arrange_menu(rows, lineup, limit, pack)))
        .collect()
}

/// A number in front of a folder's name only orders it.
fn shown(planned: &str) -> &str {
    order_prefix(planned).map_or(planned, |(_, name)| name)
}

type Split = fn(&str, Vec<usize>, &[Row], usize) -> Vec<(String, Vec<usize>)>;

fn arrange_menu(rows: &[Row], lineup: Lineup, limit: usize, split: Split) -> Result<Menu> {
    let included = || rows.iter().enumerate().filter(move |(_, row)| row.include && row.lineup == lineup);
    // "Shooters" typed into the plan means the folder "1. Shooters" if there is one.
    let mut known: HashMap<String, (u32, String, String)> = HashMap::new();
    for name in included().flat_map(|(_, row)| &row.folders) {
        let (number, sorted) = folder_order(name);
        let place = (number, sorted, name.clone());
        let first = known.entry(shown(name).to_lowercase()).or_insert_with(|| place.clone());
        if place < *first {
            *first = place;
        }
    }
    let mut planned: BTreeMap<&(u32, String, String), Vec<usize>> = BTreeMap::new();
    let mut loose = Vec::new();
    for (index, row) in included() {
        if row.folders.is_empty() {
            loose.push(index);
        }
        let places: BTreeSet<_> = row.folders.iter().map(|name| &known[&shown(name).to_lowercase()]).collect();
        for place in places {
            planned.entry(place).or_default().push(index);
        }
    }
    let in_order = |games: &mut Vec<usize>| {
        games.sort_by_cached_key(|&game| (rows[game].order.unwrap_or(u32::MAX), sort_key(&rows[game].title), game));
    };
    in_order(&mut loose);
    let mut folders = Vec::new();
    for ((_, _, name), mut games) in planned {
        in_order(&mut games);
        folders.extend(split(shown(name), games, rows, limit).into_iter().map(|(shown, games)| Folder { name: shown, planned: name.clone(), games }));
    }
    ensure!(
        folders.len() + loose.len() <= MENU_LIMIT,
        "The {} menu would have {} entries ({} folders and {} single games), but the console shows at most {MENU_LIMIT}. Merge some folders, or move some to the {} menu.",
        lineup.label(),
        folders.len() + loose.len(),
        folders.len(),
        loose.len(),
        Lineup::BOTH[1 - lineup as usize].label()
    );
    Ok(Menu { lineup, folders, loose })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::tests::row;

    fn titles(count: usize) -> Vec<Row> {
        // Spread over the alphabet like a real collection.
        (0..count).map(|n| row(&format!("{}{:03}", char::from(b'A' + (n * 7 % 26) as u8), n), &["Shooters"])).collect()
    }

    #[test]
    fn a_full_library_splits_into_even_lettered_folders() {
        let rows = titles(730);
        let menu = &arrange(&rows, FOLDER_LIMIT).unwrap()[0];
        assert!(menu.folders.len() <= 26, "{}", menu.folders.len());
        assert!(menu.folders.iter().all(|folder| (8..=FOLDER_LIMIT).contains(&folder.games.len())));
        let mut all: Vec<usize> = menu.folders.iter().flat_map(|folder| folder.games.clone()).collect();
        all.sort();
        assert_eq!(all, (0..730).collect::<Vec<_>>());
        assert_eq!(menu.folders[0].name.split(' ').next(), Some("Shooters"));
        assert!(menu.folders.windows(2).all(|pair| pair[0].name != pair[1].name));
    }

    #[test]
    fn collections_too_big_for_lettered_folders_are_packed_tightly() {
        let menu = &arrange(&titles(2_400), FOLDER_LIMIT).unwrap()[0];
        assert_eq!(menu.folders.len(), 49);
        assert_eq!(menu.folders[0].name, "Shooters 1 A-A");
        assert!(arrange(&titles(2_500), FOLDER_LIMIT).is_err());
    }

    #[test]
    fn small_folders_keep_their_name_and_numbers_only_order_them() {
        let rows = vec![row("B", &["2 - Later"]), row("The A", &["2 - Later"]), row("C", &["10 - Last"]), row("D", &["1 - First", "2 - Later"])];
        let menu = &arrange(&rows, 49).unwrap()[0];
        assert_eq!(menu.folders.iter().map(|folder| folder.name.as_str()).collect::<Vec<_>>(), ["First", "Later", "Last"]);
        assert_eq!(menu.folders[1].games, [1, 0, 3]); // The article is ignored.
    }

    #[test]
    fn a_folder_is_found_without_its_number_or_capitals() {
        let rows = vec![row("A", &["1. Favourites"]), row("B", &["favourites"]), row("C", &["2. Shooters", "Favourites", "1. Favourites"])];
        let menu = &arrange(&rows, 49).unwrap()[0];
        let folders: Vec<_> = menu.folders.iter().map(|folder| (folder.name.as_str(), folder.planned.as_str(), folder.games.len())).collect();
        assert_eq!(folders, [("Favourites", "1. Favourites", 3), ("Shooters", "2. Shooters", 1)]);
    }

    #[test]
    fn one_crowded_letter_and_custom_orders_still_fit() {
        let rows: Vec<Row> = (0..120).map(|n| row(&format!("Super {n:03}"), &["All"])).collect();
        let menu = &arrange(&rows, 49).unwrap()[0];
        assert_eq!(menu.folders.iter().map(|folder| folder.name.as_str()).collect::<Vec<_>>(), ["All S 1", "All S 2", "All S 3"]);
        let mut rows = rows;
        rows.iter_mut().enumerate().for_each(|(n, row)| row.order = Some(120 - n as u32));
        let menu = &arrange(&rows, 49).unwrap()[0];
        assert_eq!(menu.folders[0].name, "All 1");
        assert_eq!(menu.folders[0].games[0], 119);
    }

    #[test]
    fn too_many_folders_is_explained_before_anything_is_written() {
        let rows: Vec<Row> = (0..51).map(|n| row("Game", &[&format!("Folder {n}")])).collect();
        let error = arrange(&rows, 49).unwrap_err().to_string();
        assert!(error.contains("51 entries") && error.contains("TurboGrafx-16 menu"), "{error}");
        let mut skipped = rows;
        skipped[0].include = false;
        assert_eq!(arrange(&skipped, 49).unwrap()[0].folders.len(), 50);
        assert!(arrange(&skipped, 50).is_err());
    }
}
