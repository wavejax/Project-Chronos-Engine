//! Finding games in a folder the user has arranged.
//!
//! Folders become menu folders. A folder holding a single disc of the same name
//! is that disc's own folder instead, as CD images are usually kept.
use crate::{
    facts::Facts,
    hucard,
    names::{key, parse, Language, ParsedName, Region},
};
use anyhow::{Context, Result};
use std::{
    collections::HashSet,
    fs,
    io::{Cursor, Read},
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Format {
    HuCard,
    /// A console archive (`.pce.m`), whose encryption depends on its file name.
    PackedHuCard,
    /// Name of the ROM inside a ZIP file.
    ZippedHuCard(String),
    Cue,
    Chd,
    Pcd,
}

impl Format {
    pub fn is_cd(&self) -> bool {
        matches!(self, Format::Pcd) || self.is_converted()
    }
    /// Whether it has to be converted into the console's own CD format.
    pub fn is_converted(&self) -> bool {
        matches!(self, Format::Cue | Format::Chd)
    }
}

#[derive(Clone, Debug)]
pub struct Source {
    /// Relative to the scanned folder.
    pub path: PathBuf,
    pub format: Format,
    pub name: ParsedName,
    /// Position in `Facts::games`.
    pub fact: Option<usize>,
    /// Names of the folders above it, without its own folder.
    pub menu: Vec<String>,
    /// Folder that contains only this game.
    pub own_folder: Option<PathBuf>,
    /// Corrections that will be made to the ROM.
    pub changes: Vec<&'static str>,
}

impl Source {
    pub fn is_cd(&self) -> bool {
        self.format.is_cd()
    }
    /// File name without its extension.
    pub fn stem(&self) -> String {
        stem(&self.path)
    }
    pub fn is_supergrafx(&self) -> bool {
        let name = match &self.format {
            Format::ZippedHuCard(inner) => inner.to_lowercase(),
            _ => self.path.to_string_lossy().to_lowercase(),
        };
        name.ends_with(".sgx") || name.ends_with(".sgx.m")
    }
}

#[derive(Debug, Default)]
pub struct Found {
    pub games: Vec<Source>,
    /// Image files, relative to the scanned folder.
    pub pictures: Vec<PathBuf>,
    /// Files that look like games but cannot be used, with the reason.
    pub skipped: Vec<(PathBuf, String)>,
}

pub const PICTURES: [&str; 6] = ["png", "jpg", "jpeg", "webp", "bmp", "gif"];

fn extension(path: &Path) -> String {
    path.extension().unwrap_or_default().to_string_lossy().to_lowercase()
}
pub fn is_picture(path: &Path) -> bool {
    PICTURES.contains(&extension(path).as_str())
}

/// File name without extensions, including the double one of packed cards.
fn stem(path: &Path) -> String {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let lower = name.to_lowercase();
    let end = [".pce.m", ".sgx.m"].iter().find(|suffix| lower.ends_with(*suffix)).map_or_else(
        || name.rfind('.').filter(|at| *at > 0).unwrap_or(name.len()),
        |suffix| name.len() - suffix.len(),
    );
    name[..end].to_owned()
}

/// How a file named in a plan has to be read.
pub(crate) fn format_of(path: &Path) -> Result<Format> {
    let lower = path.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
    anyhow::ensure!(path.is_file(), "The file is no longer there: {}", path.display());
    Ok(match extension(path).as_str() {
        "pce" | "sgx" => Format::HuCard,
        "m" if lower.ends_with(".pce.m") || lower.ends_with(".sgx.m") => Format::PackedHuCard,
        "pcd" => Format::Pcd,
        "cue" => Format::Cue,
        "chd" => Format::Chd,
        "zip" => Format::ZippedHuCard(zipped_hucard(path)?.context("The ZIP file does not contain exactly one HuCard")?),
        _ => anyhow::bail!("Not a supported game file: {}", path.display()),
    })
}

fn zipped_hucard(path: &Path) -> Result<Option<String>> {
    let archive = zip::ZipArchive::new(fs::File::open(path)?).context("not a readable ZIP file")?;
    let mut cards = archive.file_names().filter(|name| {
        let name = name.to_lowercase();
        name.ends_with(".pce") || name.ends_with(".sgx")
    });
    let first = cards.next().map(str::to_owned);
    Ok(first.filter(|_| cards.next().is_none()))
}

/// The ROM image of a card, however it is stored, with known faults corrected.
pub fn read_hucard(path: &Path, format: &Format) -> Result<hucard::HuCard> {
    let bytes = match format {
        Format::HuCard => fs::read(path)?,
        Format::PackedHuCard => {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            m2_mzs::unpack_default(&fs::read(path)?, &name)
                .context("cannot be opened; packed cards must keep their original file name")?
        }
        Format::ZippedHuCard(inner) => {
            let mut archive = zip::ZipArchive::new(Cursor::new(fs::read(path)?))?;
            let mut bytes = Vec::new();
            archive.by_name(inner)?.take(16 * 1024 * 1024).read_to_end(&mut bytes)?;
            bytes
        }
        Format::Cue | Format::Chd | Format::Pcd => anyhow::bail!("not a HuCard"),
    };
    hucard::clean(bytes)
}

struct Directory {
    path: PathBuf,
    files: Vec<PathBuf>,
    children: Vec<Directory>,
}

impl Directory {
    fn read(root: &Path, path: PathBuf) -> Result<Self> {
        let mut directory = Directory { path, files: Vec::new(), children: Vec::new() };
        let absolute = root.join(&directory.path);
        let mut entries = fs::read_dir(&absolute)
            .with_context(|| format!("Open folder {}", absolute.display()))?
            .collect::<Result<Vec<_>, _>>()?;
        entries.sort_by_key(|entry| entry.file_name().to_string_lossy().to_lowercase());
        for entry in entries {
            let name = entry.file_name();
            let text = name.to_string_lossy();
            if text.starts_with(['.', '$']) || text == "System Volume Information" || text == "__MACOSX" {
                continue;
            }
            let path = directory.path.join(&name);
            // `metadata` follows links, so a linked game or folder also works.
            match fs::metadata(entry.path()) {
                Ok(info) if info.is_dir() => {
                    // An existing library is output, not a folder of games.
                    if !entry.path().join(".chronos-library-v2").exists() && !entry.path().join("m2engage").exists() {
                        directory.children.push(Directory::read(root, path)?);
                    }
                }
                Ok(info) if info.is_file() => directory.files.push(path),
                _ => {}
            }
        }
        Ok(directory)
    }

    fn has_games(&self) -> bool {
        self.files.iter().any(|file| matches!(extension(file).as_str(), "pce" | "sgx" | "m" | "cue" | "chd" | "pcd" | "zip"))
            || self.children.iter().any(Directory::has_games)
    }
}

fn is_generic(stem: &str) -> bool {
    matches!(key(stem).as_str(), "disc" | "disk" | "game" | "image" | "cd" | "cdimage" | "rom" | "track" | "track01" | "disc1" | "cd1")
}

fn names_agree(folder: &str, stem: &str) -> bool {
    let (a, b) = (key(&parse(folder).title), key(&parse(stem).title));
    a == b || (a.len() >= 5 && b.starts_with(&a)) || (b.len() >= 5 && a.starts_with(&b)) || is_generic(stem)
}

pub fn scan(root: &Path, facts: &Facts) -> Result<Found> {
    let tree = Directory::read(root, PathBuf::new())?;
    let mut found = Found::default();
    visit(root, &tree, facts, &mut found);
    Ok(found)
}

fn visit(root: &Path, directory: &Directory, facts: &Facts, found: &mut Found) {
    let mut games: Vec<(PathBuf, Format)> = Vec::new();
    let mut tracks: HashSet<String> = HashSet::new();
    let mut leftovers: Vec<(PathBuf, &str)> = Vec::new();
    for file in &directory.files {
        let lower = file.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
        let absolute = root.join(file);
        match extension(file).as_str() {
            _ if is_picture(file) => found.pictures.push(file.clone()),
            "pce" | "sgx" => games.push((file.clone(), Format::HuCard)),
            "m" if lower.ends_with(".pce.m") || lower.ends_with(".sgx.m") => games.push((file.clone(), Format::PackedHuCard)),
            "pcd" => games.push((file.clone(), Format::Pcd)),
            "cue" => match pcd_core::cue::CueSheet::parse_file(&absolute) {
                Ok(sheet) => {
                    let missing = sheet.files.iter().find(|track| !absolute.with_file_name(&track.filename).is_file());
                    tracks.extend(sheet.files.iter().map(|track| track.filename.to_lowercase()));
                    match missing {
                        None => games.push((file.clone(), Format::Cue)),
                        Some(track) => found.skipped.push((file.clone(), format!("its track \"{}\" is missing", track.filename))),
                    }
                }
                Err(error) => found.skipped.push((file.clone(), format!("{error:#}"))),
            },
            "zip" => match zipped_hucard(&absolute) {
                Ok(Some(inner)) => games.push((file.clone(), Format::ZippedHuCard(inner))),
                Ok(None) => found.skipped.push((file.clone(), "unzip it first (only ZIP files with one HuCard are read directly)".into())),
                Err(error) => found.skipped.push((file.clone(), format!("{error:#}"))),
            },
            "7z" | "rar" => found.skipped.push((file.clone(), "extract it first".into())),
            "chd" => match pcd_core::chd_checksum(&absolute) {
                Ok(_) => games.push((file.clone(), Format::Chd)),
                Err(error) => found.skipped.push((file.clone(), format!("{error:#}"))),
            },
            "ccd" | "img" | "mds" | "mdf" | "nrg" => found.skipped.push((file.clone(), "save it as CUE/BIN first".into())),
            "ips" | "bps" | "ppf" | "xdelta" | "ups" => found.skipped.push((file.clone(), "this is a patch; apply it to the game first".into())),
            "bin" | "iso" => leftovers.push((file.clone(), "no CUE file mentions it")),
            _ => {}
        }
    }
    for (file, reason) in leftovers {
        if !tracks.contains(&file.file_name().unwrap_or_default().to_string_lossy().to_lowercase()) {
            found.skipped.push((file, reason.into()));
        }
    }

    let folders: Vec<String> = directory.path.iter().map(|part| part.to_string_lossy().into_owned()).collect();
    let alone = games.len() == 1 && !directory.children.iter().any(Directory::has_games);
    for (path, format) in games {
        let stem = stem(&path);
        let own = alone && folders.last().is_some_and(|folder| names_agree(folder, &stem));
        let mut name = parse(&stem);
        if own {
            let folder = parse(folders.last().unwrap());
            if is_generic(&stem) {
                name.title = folder.title;
            }
            if name.region == Region::Unknown {
                name.region = folder.region;
            }
            if name.language == Language::Unknown || folder.language == Language::Translated {
                name.language = folder.language;
            }
            if name.faults.is_empty() {
                name.faults = folder.faults;
            }
        }
        let is_cd = format.is_cd();
        let mut fact = facts.find(is_cd, &name.title);
        let mut changes = Vec::new();
        if !is_cd {
            match read_hucard(&root.join(&path), &format) {
                Ok(card) => {
                    changes = card.changes;
                    // A known dump settles what a bare file name leaves open.
                    if let Some(known) = facts.hucard(crc32fast::hash(&card.rom)).map(parse) {
                        fact = fact.or_else(|| facts.find(false, &known.title));
                        if name.region == Region::Unknown {
                            name.region = known.region;
                        }
                        if name.language == Language::Unknown {
                            name.language = known.language;
                        }
                    }
                }
                Err(error) => {
                    found.skipped.push((path, format!("{error:#}")));
                    continue;
                }
            }
        }
        let mut menu = folders.clone();
        let own_folder = own.then(|| {
            menu.pop();
            directory.path.clone()
        });
        // A folder called "English translations" says it for everything inside.
        if name.language != Language::English && folders.iter().any(|folder| key(folder).contains("translat")) {
            name.language = Language::Translated;
        }
        found.games.push(Source { path, format, name, fact, menu, own_folder, changes });
    }
    for child in &directory.children {
        visit(root, child, facts, found);
    }
}
