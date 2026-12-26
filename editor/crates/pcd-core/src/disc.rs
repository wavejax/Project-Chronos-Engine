//! One disc as a single timeline of 1/75-second sectors, backed by the files a
//! CUE sheet names.
use crate::{
    archive::{DiscInfo, TrackInfo},
    chd_image,
    cue::{CueFile, CueSheet, FileKind, Position, TrackMode},
    DATA_SECTOR, RAW_SECTOR,
};
use anyhow::{bail, ensure, Context, Result};
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::Path,
};

pub(crate) const CD_RATE: usize = 44_100;
const SAMPLES_PER_SECTOR: i64 = (RAW_SECTOR / 4) as i64;

enum Backing {
    /// Sector data within a BIN, ISO or WAV file.
    File { file: File, start: u64, length: u64 },
    Chd(Box<chd_image::Image>),
}

struct Source {
    backing: Backing,
    big_endian: bool,
    /// First sector, byte offset and sector size of each run in this file.
    runs: Vec<(u32, u64, u64)>,
    sectors: u32,
}

/// A stretch of the timeline stored in a file.
struct Segment {
    first: u32,
    sectors: u32,
    source: usize,
    offset: u64,
    /// Bytes from one sector to the next, and to the user data within one.
    stride: u64,
    skip: usize,
}

pub(crate) struct Disc {
    pub(crate) info: DiscInfo,
    sources: Vec<Source>,
    audio: Vec<Segment>,
    /// `first` counts stored data sectors here, not disc sectors.
    data: Vec<Segment>,
}

/// Locate the samples of a 44.1 kHz, 16-bit stereo WAV file.
fn wave_data(file: &mut File, name: &str) -> Result<(u64, u64)> {
    let total = file.metadata()?.len();
    let mut header = [0; 12];
    file.read_exact(&mut header).with_context(|| format!("{name} is not a WAV file"))?;
    ensure!(&header[..4] == b"RIFF" && &header[8..] == b"WAVE", "{name} is not a WAV file");
    let (mut position, mut supported) = (12u64, false);
    loop {
        let mut chunk = [0; 8];
        file.read_exact(&mut chunk).with_context(|| format!("{name} has no sample data"))?;
        let length = u64::from(u32::from_le_bytes(chunk[4..].try_into().unwrap()));
        position += 8;
        if &chunk[..4] == b"fmt " {
            let mut format = [0; 16];
            ensure!(length >= 16, "{name} has an invalid WAV header");
            file.read_exact(&mut format)?;
            let short = |at: usize| u16::from_le_bytes([format[at], format[at + 1]]);
            let rate = u32::from_le_bytes(format[4..8].try_into().unwrap());
            ensure!(
                matches!(short(0), 1 | 0xfffe) && short(2) == 2 && rate as usize == CD_RATE && short(14) == 16,
                "{name} must be 44.1 kHz, 16-bit stereo PCM (it is {rate} Hz, {} bits, {} channels)",
                short(14),
                short(2)
            );
            supported = true;
        } else if &chunk[..4] == b"data" {
            ensure!(supported, "{name} has no WAV format description");
            return Ok((position, length.min(total.saturating_sub(position))));
        }
        position += length + length % 2;
        file.seek(SeekFrom::Start(position))?;
    }
}

fn open(directory: &Path, entry: &CueFile, sheet: &CueSheet, index: usize) -> Result<Source> {
    let path = directory.join(&entry.filename);
    let mut file = File::open(&path).with_context(|| format!("Open track file {}", path.display()))?;
    let (start, length) = match entry.kind {
        FileKind::Wave => wave_data(&mut file, &entry.filename)?,
        FileKind::Binary | FileKind::Motorola => (0, file.metadata()?.len()),
    };
    // Tracks of different sector sizes can share one BIN, so byte offsets have
    // to be accumulated from the start of the file.
    let mut runs: Vec<(u32, u64, u64)> = Vec::new();
    for track in &sheet.tracks {
        let begins = [track.index0, Some(track.index1)]
            .into_iter()
            .flatten()
            .find(|position| position.file == index);
        let Some(position) = begins else { continue };
        let size = track.mode.sector_size();
        let sector = if runs.is_empty() { 0 } else { position.sector };
        let offset = runs.last().map_or(0, |(first, offset, size)| offset + u64::from(sector - first) * size);
        runs.push((sector, offset, size));
    }
    let Some(&(first, offset, size)) = runs.last() else {
        bail!("{} is listed but contains no track", entry.filename);
    };
    ensure!(length > offset, "{} is shorter than its CUE sheet says", entry.filename);
    let tail = length - offset;
    let is_audio = sheet
        .tracks
        .iter()
        .rfind(|track| track.index1.file == index || track.index0.is_some_and(|p| p.file == index))
        .is_some_and(|track| track.mode == TrackMode::Audio);
    // Audio rips may stop part-way through a sector; the rest is silence.
    ensure!(
        tail % size == 0 || (is_audio && tail > size),
        "{} does not contain a whole number of {size}-byte sectors",
        entry.filename
    );
    let sectors = first + u32::try_from(tail.div_ceil(size)).context("Track file is too large")?;
    Ok(Source { backing: Backing::File { file, start, length }, big_endian: entry.kind == FileKind::Motorola, runs, sectors })
}

impl Source {
    fn byte_offset(&self, sector: u32) -> u64 {
        let (first, offset, size) = self.runs.iter().rfind(|run| run.0 <= sector).unwrap_or(&self.runs[0]);
        offset + u64::from(sector - first) * size
    }

    /// Bytes past the end of the file read as zero.
    fn read(&mut self, offset: u64, bytes: &mut [u8]) -> Result<()> {
        let (file, start, length) = match &mut self.backing {
            Backing::File { file, start, length } => (file, *start, *length),
            Backing::Chd(image) => return image.read(offset, bytes),
        };
        let available = length.saturating_sub(offset).min(bytes.len() as u64) as usize;
        file.seek(SeekFrom::Start(start + offset))?;
        file.read_exact(&mut bytes[..available])?;
        bytes[available..].fill(0);
        Ok(())
    }
}

impl Disc {
    /// Open a CUE sheet with its tracks, or a CHD image.
    pub(crate) fn open(path: &Path) -> Result<Self> {
        let is_chd = path.extension().is_some_and(|extension| extension.eq_ignore_ascii_case("chd"));
        let disc = if is_chd { Self::open_chd(path)? } else { Self::open_cue(path)? };
        ensure!(disc.info.sectors() < 100 * 60 * crate::SECTORS_PER_SECOND, "The disc is longer than a CD can be");
        Ok(disc)
    }

    fn open_chd(path: &Path) -> Result<Self> {
        let (image, tracks) = chd_image::Image::open(path)?;
        let source = Source { backing: Backing::Chd(Box::new(image)), big_endian: true, runs: Vec::new(), sectors: 0 };
        let mut disc = Disc { info: DiscInfo::default(), sources: vec![source], audio: Vec::new(), data: Vec::new() };
        let (mut lsn, mut stored_data, mut gap) = (0u32, 0u32, 0u32);
        for track in tracks {
            let is_audio = track.kind == "AUDIO";
            let skip = match track.kind.as_str() {
                "AUDIO" | "MODE1" => 0,
                "MODE1_RAW" => 16,
                other => bail!("Track {:02} uses {other}, which PC Engine discs do not", track.number),
            };
            let segment = |first: u32, sectors: u32, start: u32| Segment {
                first, sectors, source: 0, offset: u64::from(start) * RAW_SECTOR as u64, stride: RAW_SECTOR as u64, skip,
            };
            let pregap = gap + track.pregap;
            let stored = if track.pregap_stored { track.pregap } else { 0 };
            let (offset, length) = (lsn + pregap, track.sectors - stored);
            ensure!(length > 0, "Track {:02} is empty", track.number);
            if is_audio {
                // A stored pregap directly precedes the track itself.
                disc.audio.push(segment(offset - stored, track.sectors, track.start));
            } else {
                disc.data.push(segment(stored_data, length, track.start + stored));
                stored_data += length;
            }
            disc.info.tracks.push(TrackInfo { is_audio, pregap, offset, length });
            lsn = offset + length;
            gap = track.postgap;
        }
        Ok(disc)
    }

    fn open_cue(cue: &Path) -> Result<Self> {
        let sheet = CueSheet::parse_file(cue).context("Invalid CUE sheet")?;
        let directory = cue.parent().unwrap_or(Path::new(""));
        let sources = sheet
            .files
            .iter()
            .enumerate()
            .map(|(index, file)| open(directory, file, &sheet, index))
            .collect::<Result<Vec<_>>>()?;
        let mut disc = Disc { info: DiscInfo::default(), sources, audio: Vec::new(), data: Vec::new() };
        let (mut lsn, mut stored_data, mut gap) = (0u32, 0u32, 0u32);
        for (index, track) in sheet.tracks.iter().enumerate() {
            let is_audio = track.mode == TrackMode::Audio;
            let after = sheet.tracks.get(index + 1).map(|next| next.index0.unwrap_or(next.index1));
            let mut pregap = gap + track.pregap;
            lsn += pregap;
            if let Some(start) = track.index0 {
                for (position, sectors) in disc.span(start, track.index1) {
                    if is_audio {
                        disc.push(true, lsn, position, sectors, track.mode);
                    }
                    pregap += sectors;
                    lsn += sectors;
                }
            }
            let offset = lsn;
            let last_file = sheet.files.len() - 1;
            let end = after.unwrap_or(Position { file: last_file, sector: disc.sources[last_file].sectors });
            for (position, sectors) in disc.span(track.index1, end) {
                if is_audio {
                    disc.push(true, lsn, position, sectors, track.mode);
                } else {
                    disc.push(false, stored_data, position, sectors, track.mode);
                    stored_data += sectors;
                }
                lsn += sectors;
            }
            ensure!(lsn > offset, "Track {:02} is empty", track.number);
            disc.info.tracks.push(TrackInfo { is_audio, pregap, offset, length: lsn - offset });
            gap = track.postgap;
        }
        Ok(disc)
    }

    /// File runs between two positions, which may lie in different files.
    fn span(&self, from: Position, to: Position) -> Vec<(Position, u32)> {
        (from.file..=to.file)
            .filter_map(|file| {
                let first = if file == from.file { from.sector } else { 0 };
                let last = if file == to.file { to.sector } else { self.sources[file].sectors };
                let last = last.min(self.sources[file].sectors);
                (last > first).then_some((Position { file, sector: first }, last - first))
            })
            .collect()
    }

    fn push(&mut self, audio: bool, first: u32, at: Position, sectors: u32, mode: TrackMode) {
        let offset = self.sources[at.file].byte_offset(at.sector);
        let skip = if mode == TrackMode::Mode1Raw { 16 } else { 0 };
        let segment = Segment { first, sectors, source: at.file, offset, stride: mode.sector_size(), skip };
        let list = if audio { &mut self.audio } else { &mut self.data };
        list.push(segment);
    }

    pub(crate) fn data_sectors(&self) -> u32 {
        self.data.last().map_or(0, |segment| segment.first + segment.sectors)
    }

    /// User data of stored data sectors, counted across all data tracks.
    pub(crate) fn read_data(&mut self, first: u32, count: u32) -> Result<Vec<u8>> {
        let mut out = Vec::with_capacity(count as usize * DATA_SECTOR);
        for segment in &self.data {
            let from = first.max(segment.first);
            let to = (first + count).min(segment.first + segment.sectors);
            if from >= to {
                continue;
            }
            let mut raw = vec![0; (to - from) as usize * segment.stride as usize];
            self.sources[segment.source].read(segment.offset + u64::from(from - segment.first) * segment.stride, &mut raw)?;
            for sector in raw.chunks_exact(segment.stride as usize) {
                out.extend_from_slice(&sector[segment.skip..segment.skip + DATA_SECTOR]);
            }
        }
        ensure!(out.len() == count as usize * DATA_SECTOR, "Data track is incomplete");
        Ok(out)
    }

    /// CD audio from `first` (a sample position, which may lie before or after
    /// the disc). Returns whether anything other than digital silence was read.
    pub(crate) fn read_audio(&mut self, first: i64, left: &mut [f32], right: &mut [f32]) -> Result<bool> {
        left.fill(0.0);
        right.fill(0.0);
        let end = first + left.len() as i64;
        let mut sound = false;
        for segment in &self.audio {
            let start = i64::from(segment.first) * SAMPLES_PER_SECTOR;
            let from = first.max(start);
            let to = end.min(start + i64::from(segment.sectors) * SAMPLES_PER_SECTOR);
            if from >= to {
                continue;
            }
            let source = &mut self.sources[segment.source];
            let mut bytes = vec![0; (to - from) as usize * 4];
            source.read(segment.offset + (from - start) as u64 * 4, &mut bytes)?;
            let at = (from - first) as usize;
            for (n, frame) in bytes.chunks_exact(4).enumerate() {
                let sample = |i: usize| {
                    let pair = [frame[i], frame[i + 1]];
                    if source.big_endian { i16::from_be_bytes(pair) } else { i16::from_le_bytes(pair) }
                };
                let (l, r) = (sample(0), sample(2));
                sound |= l != 0 || r != 0;
                left[at + n] = f32::from(l) / 32768.0;
                right[at + n] = f32::from(r) / 32768.0;
            }
        }
        Ok(sound)
    }
}
