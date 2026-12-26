//! CD images in MAME's compressed CHD format, as made by `chdman createcd`.
use crate::RAW_SECTOR;
use anyhow::{anyhow, ensure, Context, Result};
use std::{fs::File, io::BufReader, path::Path};

/// Every sector is stored with 96 bytes of subcode after it.
const FRAME: usize = RAW_SECTOR + 96;
/// Tracks start at multiples of this many sectors.
const TRACK_ALIGNMENT: u32 = 4;

pub(crate) struct Image {
    chd: chd::Chd<BufReader<File>>,
    compressed: Vec<u8>,
    hunk: Vec<u8>,
    loaded: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Track {
    pub number: u32,
    pub kind: String,
    /// Where the track's stored sectors begin in the image.
    pub start: u32,
    /// Stored sectors, including a stored pregap.
    pub sectors: u32,
    pub pregap: u32,
    pub pregap_stored: bool,
    pub postgap: u32,
}

/// `TRACK:2 TYPE:MODE1_RAW SUBTYPE:NONE FRAMES:300 PREGAP:225 PGTYPE:VMODE1_RAW ...`
fn read_track(text: &str) -> Result<Track> {
    let value = |name: &str| text.split_whitespace().find_map(|word| word.split_once(':').filter(|(key, _)| *key == name)).map(|(_, value)| value);
    let number = |name: &str| value(name).map_or(Ok(0), str::parse::<u32>).with_context(|| format!("Invalid {name} in \"{text}\""));
    let track = Track {
        number: number("TRACK")?,
        kind: value("TYPE").context("A track has no type")?.to_owned(),
        start: 0,
        sectors: number("FRAMES")?,
        pregap: number("PREGAP")?,
        // A leading V marks a pregap that is part of the stored sectors.
        pregap_stored: value("PGTYPE").is_some_and(|kind| kind.starts_with('V')),
        postgap: number("POSTGAP")?,
    };
    ensure!(!track.pregap_stored || track.sectors > track.pregap, "Track {} is empty", track.number);
    Ok(track)
}

fn open(path: &Path) -> Result<chd::Chd<BufReader<File>>> {
    let file = File::open(path).with_context(|| format!("Open {}", path.display()))?;
    let chd = chd::Chd::open(BufReader::new(file), None).map_err(|error| anyhow!("{} is not a usable CHD file: {error}", path.display()))?;
    ensure!(!chd.header().has_parent(), "{} depends on another CHD file", path.display());
    ensure!(
        chd.header().unit_bytes() as usize == FRAME && chd.header().hunk_size() as usize % FRAME == 0,
        "{} is not a CD image",
        path.display()
    );
    Ok(chd)
}

/// The checksum `chdman` stores for the whole disc, which identifies it.
pub fn chd_checksum(path: &Path) -> Result<String> {
    let checksum = open(path)?.header().sha1().context("This CHD file is too old to have a checksum")?;
    Ok(checksum.iter().map(|byte| format!("{byte:02x}")).collect())
}

impl Image {
    pub(crate) fn open(path: &Path) -> Result<(Self, Vec<Track>)> {
        let mut chd = open(path)?;
        let metadata: Vec<chd::metadata::Metadata> = chd.metadata_refs().try_into().map_err(|error| anyhow!("Read the CHD track list: {error}"))?;
        let mut tracks = metadata
            .iter()
            .filter(|entry| [*b"CHT2", *b"CHTR"].contains(&entry.metatag.to_be_bytes()))
            .map(|entry| read_track(String::from_utf8_lossy(&entry.value).trim_end_matches('\0')))
            .collect::<Result<Vec<_>>>()?;
        tracks.sort_by_key(|track| track.number);
        ensure!(!tracks.is_empty(), "{} is not a CD image", path.display());
        let mut start = 0;
        for track in &mut tracks {
            track.start = start;
            start += track.sectors.next_multiple_of(TRACK_ALIGNMENT);
        }
        let hunk = chd.get_hunksized_buffer();
        Ok((Self { chd, compressed: Vec::new(), hunk, loaded: None }, tracks))
    }

    /// Read as if the image were plain 2352-byte sectors without subcode.
    pub(crate) fn read(&mut self, offset: u64, bytes: &mut [u8]) -> Result<()> {
        let per_hunk = self.hunk.len() / FRAME;
        let mut done = 0;
        while done < bytes.len() {
            let position = offset as usize + done;
            let (sector, inside) = (position / RAW_SECTOR, position % RAW_SECTOR);
            let number = (sector / per_hunk) as u32;
            if self.loaded != Some(number) {
                self.loaded = None;
                self.chd
                    .hunk(number)
                    .and_then(|mut hunk| hunk.read_hunk_in(&mut self.compressed, &mut self.hunk))
                    .map_err(|error| anyhow!("The CHD file is damaged: {error}"))?;
                self.loaded = Some(number);
            }
            let from = sector % per_hunk * FRAME + inside;
            let count = (RAW_SECTOR - inside).min(bytes.len() - done);
            bytes[done..done + count].copy_from_slice(&self.hunk[from..from + count]);
            done += count;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn track_descriptions_say_whether_the_pregap_is_stored() {
        let track = read_track("TRACK:2 TYPE:MODE1_RAW SUBTYPE:NONE FRAMES:525 PREGAP:225 PGTYPE:VMODE1_RAW PGSUB:NONE POSTGAP:0").unwrap();
        assert_eq!((track.number, track.kind.as_str(), track.sectors, track.pregap, track.pregap_stored), (2, "MODE1_RAW", 525, 225, true));
        let track = read_track("TRACK:3 TYPE:AUDIO SUBTYPE:NONE FRAMES:100 PREGAP:150 PGTYPE:MODE1 PGSUB:RW POSTGAP:0").unwrap();
        assert!(!track.pregap_stored);
        let track = read_track("TRACK:1 TYPE:AUDIO SUBTYPE:NONE FRAMES:300").unwrap();
        assert_eq!((track.pregap, track.pregap_stored), (0, false));
        assert!(read_track("TRACK:x TYPE:AUDIO FRAMES:1").is_err());
        assert!(read_track("TRACK:1 FRAMES:1").is_err());
    }
}
