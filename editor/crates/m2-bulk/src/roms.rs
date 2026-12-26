//! The library's shared ROM store: adding cards, converting discs, and knowing
//! what is already there.
//!
//! Games are identified by content, so renaming or moving a file neither stores
//! it twice nor separates it from its saves.
use crate::{
    drive,
    names::unaccented,
    plural,
    scan::{self, Format},
    Event, Progress,
};
use anyhow::{anyhow, ensure, Context, Result};
use m2_import::BiosConfig;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Mutex,
    },
};

const RECORD: &str = ".chronos-bulk.json";
const UNFINISHED: &str = ".chronos-unfinished-";
/// Stored in each archive; the original editor uses the same value.
const ARCHIVE_KEY: u32 = 0x4348_524f;

pub(crate) fn digest(bytes: &[u8]) -> String {
    Sha1::digest(bytes).iter().map(|byte| format!("{byte:02x}")).collect()
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Stored {
    file: String,
    size: u64,
}

#[derive(Default, Serialize, Deserialize)]
struct Record {
    /// Content key to stored file.
    roms: BTreeMap<String, Stored>,
    /// Stamp of a source file to its content key.
    #[serde(default)]
    sources: BTreeMap<String, String>,
}

/// One game file to have in the store.
pub(crate) struct Wanted {
    pub path: PathBuf,
    pub title: String,
    /// `us` or `jp`, only used to make file names recognisable.
    pub region: String,
}

/// Why a game could not be made available.
pub(crate) struct Failure {
    pub error: anyhow::Error,
    /// Its file could not be read, so there is no telling which game it is.
    pub unread: bool,
}

pub(crate) struct Pool {
    library: PathBuf,
    directory: PathBuf,
    record: Record,
}

/// Samples spread over a music track, enough to tell recordings apart.
fn sample(path: &Path, hash: &mut Sha1) -> Result<()> {
    const BLOCK: u64 = 32 * 1024;
    let mut file = fs::File::open(path).with_context(|| format!("Open {}", path.display()))?;
    let last = file.metadata()?.len().saturating_sub(BLOCK);
    for part in 1..=4 {
        let mut block = Vec::with_capacity(BLOCK as usize);
        file.seek(SeekFrom::Start(last / 5 * part))?;
        file.by_ref().take(BLOCK).read_to_end(&mut block)?;
        hash.update(&block);
    }
    Ok(())
}

fn whole(path: &Path, hash: &mut Sha1) -> Result<()> {
    let mut file = fs::File::open(path).with_context(|| format!("Open {}", path.display()))?;
    let mut block = vec![0; 1024 * 1024];
    loop {
        match file.read(&mut block)? {
            0 => return Ok(()),
            count => hash.update(&block[..count]),
        }
    }
}

/// Names, sizes and dates of a game's files. While these are unchanged, its
/// contents do not have to be read again.
fn stamp(files: &[PathBuf]) -> Option<String> {
    let mut text = String::new();
    for file in files {
        let info = fs::metadata(file).ok()?;
        let changed = info.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?;
        text += &format!("{}|{}|{}\n", file.display(), info.len(), changed.as_nanos());
    }
    Some(digest(text.as_bytes()))
}

/// Refuses games before the drive is full, because covers and menus come last
/// and need room as well.
struct Room<'a> {
    free: &'a (dyn Fn() -> Option<u64> + Sync),
    reserve: u64,
    /// Expected size of the files being written at the moment.
    promised: Mutex<u64>,
}

impl Room<'_> {
    fn with<T>(&self, size: u64, write: impl FnOnce() -> Result<T>) -> Result<T> {
        {
            let mut promised = self.promised.lock().unwrap();
            if let Some(free) = (self.free)() {
                ensure!(free >= *promised + size + self.reserve, "There is not enough room left on the drive");
            }
            *promised += size;
        }
        let result = write();
        *self.promised.lock().unwrap() -= size;
        result
    }
}

/// Usually a little more than a game will take in the store.
fn expected_size(path: &Path, format: &Format, audio_bitrate: i32) -> u64 {
    let size = if format.is_converted() { pcd_core::estimated_size(path, audio_bitrate).ok() } else { fs::metadata(path).ok().map(|info| info.len()) };
    size.unwrap_or(0)
}

fn readable(bytes: u64) -> String {
    if bytes >= 1_000_000_000 { format!("{:.1} GB", bytes as f64 / 1e9) } else { format!("{} MB", bytes.div_ceil(1_000_000)) }
}

/// A game that is not in the store yet.
struct New<'a> {
    game: &'a Wanted,
    key: &'a str,
    format: &'a Format,
    size: u64,
}

struct Identity {
    key: String,
    format: Format,
    stamp: Option<String>,
}

/// What a game file contains, independent of its name.
fn identify(path: &Path, known: &BTreeMap<String, String>) -> Result<Identity> {
    let format = scan::format_of(path)?;
    let mut files = vec![path.to_owned()];
    let sheet = if format == Format::Cue { Some(pcd_core::cue::CueSheet::parse_file(path)?) } else { None };
    files.extend(sheet.iter().flat_map(|sheet| &sheet.files).map(|file| path.with_file_name(&file.filename)));
    let stamp = stamp(&files);
    if let Some(key) = stamp.as_ref().and_then(|stamp| known.get(stamp)) {
        return Ok(Identity { key: key.clone(), format, stamp });
    }
    if format == Format::Chd {
        // The file already contains a checksum of the whole disc.
        return Ok(Identity { key: format!("chd-{}", pcd_core::chd_checksum(path)?), format, stamp });
    }
    let mut hash = Sha1::new();
    let kind = if let Some(sheet) = &sheet {
        for track in &sheet.tracks {
            let start = track.index0.map_or(0, |start| start.sector + 1);
            for value in [track.number, track.mode as u32, track.pregap, track.postgap, start, track.index1.sector, track.index1.file as u32] {
                hash.update(value.to_le_bytes());
            }
        }
        for (index, file) in files[1..].iter().enumerate() {
            hash.update(fs::metadata(file).with_context(|| format!("Open {}", file.display()))?.len().to_le_bytes());
            // A fan translation can change a few sectors and nothing else, so
            // data is always read completely.
            if sheet.tracks.iter().any(|track| track.index1.file == index && track.mode != pcd_core::cue::TrackMode::Audio) {
                whole(file, &mut hash)?;
            } else {
                sample(file, &mut hash)?;
            }
        }
        "disc"
    } else if format == Format::Pcd {
        whole(path, &mut hash)?;
        "pcd"
    } else {
        hash.update(&scan::read_hucard(path, &format)?.rom);
        "card"
    };
    let hash: String = hash.finalize().iter().map(|byte| format!("{byte:02x}")).collect();
    Ok(Identity { key: format!("{kind}-{hash}"), format, stamp })
}

/// Short plain name: the console mounts the drive without support for other
/// characters, so an accented file name could not be opened there.
fn file_name(title: &str, region: &str) -> String {
    let mut name = String::new();
    for c in unaccented(title).chars() {
        if c.is_ascii_alphanumeric() {
            name.push(c);
        } else if !matches!(c, '\'' | '.' | '!' | ',') && !name.is_empty() && !name.ends_with('_') {
            name.push('_');
        }
        if name.len() >= 40 {
            break;
        }
    }
    let name = name.trim_matches('_');
    format!("{}_{}", if name.is_empty() { "Game" } else { name }, if region == "us" { "U" } else { "J" })
}

impl Pool {
    pub(crate) fn open(library: &Path) -> Result<Self> {
        let directory = m2_publish::rom_store::checked_pool(library)?;
        for entry in fs::read_dir(&directory)? {
            let entry = entry?;
            // Left behind if an earlier run was interrupted.
            if entry.file_name().to_string_lossy().starts_with(UNFINISHED) {
                fs::remove_file(entry.path())?;
            }
        }
        let path = library.join(RECORD);
        let record = match fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes).with_context(|| format!("Read {}", path.display()))?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Record::default(),
            Err(error) => return Err(error.into()),
        };
        Ok(Self { library: library.to_owned(), directory, record })
    }

    fn save(&self) -> Result<()> {
        m2_publish::save_format::atomic_write(&self.library.join(RECORD), &serde_json::to_vec_pretty(&self.record)?)
            .map_err(anyhow::Error::msg)
    }

    fn stored(&self, key: &str) -> Option<String> {
        let stored = self.record.roms.get(key)?;
        let size = fs::metadata(self.directory.join(&stored.file)).ok()?.len();
        (size == stored.size).then(|| stored.file.clone())
    }

    /// Delete games this tool stored that nothing uses any more, such as discs
    /// whose game left the plan. `used` only saves looking up the usual case.
    pub(crate) fn tidy(&mut self, used: &HashSet<String>) -> Result<()> {
        let unused: Vec<String> = self.record.roms.values().map(|stored| stored.file.clone()).filter(|file| !used.contains(file)).collect();
        if unused.is_empty() {
            return Ok(());
        }
        for file in &unused {
            m2_publish::rom_store::queue_cleanup(&self.library, file)?;
        }
        // Keeps whatever a game in the library still refers to.
        m2_publish::rom_store::cleanup(&self.library)?;
        let directory = &self.directory;
        self.record.roms.retain(|_, stored| directory.join(&stored.file).exists());
        self.save()
    }

    /// Any archive holds both System Cards, including those from the console.
    fn find_bios(&self, wanted: &[Wanted], cache: &Path) -> Option<BiosConfig> {
        let stored = fs::read_dir(&self.directory).into_iter().flatten().flatten().map(|entry| entry.path());
        let is_archive = |path: &PathBuf| path.extension().is_some_and(|extension| extension.eq_ignore_ascii_case("pcd"));
        let supplied = wanted.iter().map(|wanted| wanted.path.clone());
        stored.chain(supplied).filter(is_archive).take(8).find_map(|path| m2_import::configure_bios(Some(&path), None, None, cache).ok())
    }

    /// Make every file available in the store. Results are the content key and
    /// stored file name, in the order asked for. One bad file does not stop the
    /// others, and finished conversions survive an interrupted run.
    pub(crate) fn add(&mut self, wanted: &[Wanted], bios: Option<&BiosConfig>, audio_bitrate: i32, progress: Progress<'_>) -> Result<Vec<Result<(String, String), Failure>>> {
        progress(Event::Step("Checking which games are already in the library"));
        let known = std::mem::take(&mut self.record.sources);
        let is_card = |wanted: &Wanted| !matches!(wanted.path.extension().and_then(|e| e.to_str()).map(str::to_lowercase).as_deref(), Some("cue" | "chd" | "pcd"));
        let cards: Vec<Option<Result<Identity>>> = wanted.par_iter().map(|wanted| is_card(wanted).then(|| identify(&wanted.path, &known))).collect();
        // Discs are read one at a time: a hard disk slows down badly when several
        // large files are read at once.
        let (discs, mut read) = (cards.iter().filter(|card| card.is_none()).count(), 0);
        let identified: Vec<Result<Identity>> = wanted
            .iter()
            .zip(cards)
            .map(|(wanted, card)| {
                card.unwrap_or_else(|| {
                    read += 1;
                    progress(Event::Game { done: read, total: discs, title: &wanted.title, doing: "Read" });
                    identify(&wanted.path, &known)
                })
            })
            .collect();
        self.record.sources = known;
        for found in identified.iter().flatten() {
            if let Some(stamp) = &found.stamp {
                self.record.sources.insert(stamp.clone(), found.key.clone());
            }
        }
        let mut seen = HashSet::new();
        let new: Vec<New<'_>> = wanted
            .iter()
            .zip(&identified)
            .filter_map(|(game, found)| found.as_ref().ok().map(|found| (game, found)))
            .filter(|(_, found)| self.stored(&found.key).is_none() && seen.insert(found.key.as_str()))
            .map(|(game, found)| New { game, key: &found.key, format: &found.format, size: expected_size(&game.path, &found.format, audio_bitrate) })
            .collect();

        let cache = tempfile::tempdir()?;
        let found = if bios.is_none() && new.iter().any(|new| new.format.is_converted()) {
            self.find_bios(wanted, cache.path())
        } else {
            None
        };
        let bios = bios.or(found.as_ref());
        let names: HashSet<String> = fs::read_dir(&self.directory)?
            .map(|entry| Ok(entry?.file_name().to_string_lossy().to_lowercase()))
            .collect::<Result<_>>()?;
        let names = Mutex::new(names);
        let (total, done) = (new.len(), AtomicUsize::new(0));
        let library = self.library.clone();
        let directory = self.directory.clone();
        let record = Mutex::new(std::mem::take(&mut self.record));
        let saved = Mutex::new(std::time::Instant::now());
        let free = || drive::free(&directory);
        // Covers and menus take well under a megabyte per game.
        let room = Room { free: &free, reserve: (64 + total as u64) * 1_000_000, promised: Mutex::new(0) };
        if total > 0 {
            let size = new.iter().map(|new| new.size).sum::<u64>();
            let space = match free() {
                Some(free) if free < size + room.reserve => format!(". Only {} is free, so they may not all fit", readable(free)),
                Some(free) => format!(", with {} free", readable(free)),
                None => String::new(),
            };
            progress(Event::Step(&format!("Adding {}, up to {}{space}", plural(total, "game"), readable(size))));
        }
        let failures: Vec<(String, anyhow::Error)> = new
            .par_iter()
            .filter_map(|new| {
                let result = (|| -> Result<()> {
                    let file = room.with(new.size, || store(new.game, new.format, &directory, &names, bios, audio_bitrate))?;
                    let size = fs::metadata(directory.join(&file))?.len();
                    let mut record = record.lock().unwrap();
                    record.roms.insert(new.key.to_owned(), Stored { file, size });
                    // Saved often so a long run can be resumed, but not after
                    // every small card: each save waits for the USB drive.
                    let mut saved = saved.lock().unwrap();
                    if new.format.is_converted() || saved.elapsed().as_secs() >= 2 {
                        *saved = std::time::Instant::now();
                        m2_publish::save_format::atomic_write(&library.join(RECORD), &serde_json::to_vec_pretty(&*record)?).map_err(anyhow::Error::msg)?;
                    }
                    Ok(())
                })();
                let done = done.fetch_add(1, Ordering::Relaxed) + 1;
                let doing = if new.format.is_converted() { "Converted" } else { "Added" };
                progress(Event::Game { done, total, title: &new.game.title, doing: if result.is_ok() { doing } else { "Could not add" } });
                result.err().map(|error| (new.key.to_owned(), error))
            })
            .collect();
        self.record = record.into_inner().unwrap();
        self.save()?;
        let failures: BTreeMap<String, String> = failures.into_iter().map(|(key, error)| (key, format!("{error:#}"))).collect();
        Ok(identified
            .into_iter()
            .map(|found| {
                let key = found.map_err(|error| Failure { error, unread: true })?.key;
                let file = match failures.get(&key) {
                    Some(error) => Err(anyhow!("{error}")),
                    None => self.stored(&key).context("The stored file disappeared"),
                };
                Ok((key, file.map_err(|error| Failure { error, unread: false })?))
            })
            .collect())
    }
}

/// Reserve an unused name, comparing as the FAT32 drive does.
fn reserve(names: &Mutex<HashSet<String>>, base: &str, extension: &str, stored_extension: &str) -> String {
    let mut names = names.lock().unwrap();
    (1..)
        .map(|number| if number == 1 { base.to_owned() } else { format!("{base}_{number}") })
        .find(|name| names.insert(format!("{name}{stored_extension}").to_lowercase()))
        .map(|name| format!("{name}{extension}"))
        .unwrap()
}

fn store(game: &Wanted, format: &Format, pool: &Path, names: &Mutex<HashSet<String>>, bios: Option<&BiosConfig>, audio_bitrate: i32) -> Result<String> {
    let base = file_name(&game.title, &game.region);
    match format {
        Format::Cue | Format::Chd => {
            let bios = bios.context(
                "CD games need the System Card files from your own console. Run again with the console backup folder",
            )?;
            let temporary = tempfile::Builder::new().prefix(UNFINISHED).tempfile_in(pool)?;
            let options = pcd_core::CreateOptions {
                cue_paths: &[game.path.clone()],
                out_path: temporary.path(),
                super_bios: Path::new(&bios.super_path),
                syscard: Path::new(&bios.system_path),
                arch_key: ARCHIVE_KEY,
                lz_level: Default::default(),
                progress: None,
            };
            pcd_core::create::create_with_bitrate(options, audio_bitrate)?;
            pcd_core::PcdArchive::open(temporary.path()).context("The converted disc failed its check")?;
            temporary.as_file().sync_all()?;
            let name = reserve(names, &base, ".pcd", ".pcd");
            temporary.persist_noclobber(pool.join(&name)).map_err(|error| error.error)?;
            Ok(name)
        }
        Format::Pcd => {
            pcd_core::PcdArchive::open(&game.path)?;
            let name = reserve(names, &base, ".pcd", ".pcd");
            Ok(stored_name(m2_publish::rom_store::store(&game.path, pool, &name)?))
        }
        _ => {
            let card = scan::read_hucard(&game.path, format)?;
            let source = tempfile::Builder::new().suffix(".pce").tempfile()?;
            fs::write(source.path(), &card.rom)?;
            let name = reserve(names, &base, ".pce", ".pce.m");
            Ok(stored_name(m2_publish::rom_store::store(source.path(), pool, &name)?))
        }
    }
}

fn stored_name(path: PathBuf) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stored_names_are_short_plain_and_never_collide() {
        assert_eq!(file_name("Bonk 3: Bonk's Big Adventure", "us"), "Bonk_3_Bonks_Big_Adventure_U");
        assert_eq!(file_name("Akumajō Dracula X", "jp"), "Akumajo_Dracula_X_J");
        assert_eq!(file_name("悪魔城ドラキュラ", "jp"), "Game_J");
        let long = file_name(&"Very Long Title ".repeat(9), "jp");
        assert!(long.len() <= 43 && long.is_ascii());
        let names = Mutex::new(HashSet::from(["game_j.pce.m".to_owned()]));
        assert_eq!(reserve(&names, "Game_J", ".pce", ".pce.m"), "Game_J_2.pce");
        assert_eq!(reserve(&names, "GAME_J", ".pce", ".pce.m"), "GAME_J_3.pce");
        assert_eq!(reserve(&names, "Game_J", ".pcd", ".pcd"), "Game_J.pcd");
    }

    #[test]
    fn games_that_do_not_fit_are_refused_before_they_are_written() {
        let free = Mutex::new(1_000u64);
        let left = || Some(*free.lock().unwrap());
        let room = Room { free: &left, reserve: 100, promised: Mutex::new(0) };
        let write = |size: u64| {
            room.with(size, || {
                *free.lock().unwrap() -= size;
                Ok(())
            })
        };
        assert!(write(600).is_ok());
        assert!(write(301).is_err());
        // Two files at the same time have to fit together.
        assert!(room.with(200, || write(101)).is_err());
        assert!(room.with(200, || write(100)).is_ok());
        assert!(write(200).is_ok() && write(1).is_err());
        let unknown = Room { free: &|| None, reserve: 100, promised: Mutex::new(0) };
        assert!(unknown.with(u64::MAX / 2, || Ok(())).is_ok());
        assert_eq!((readable(1), readable(41_200_000_000)), ("1 MB".to_owned(), "41.2 GB".to_owned()));
    }
}
