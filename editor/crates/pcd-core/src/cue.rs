//! CUE sheet parsing. Positions are kept per file; `disc` turns them into one
//! timeline.
use crate::SECTORS_PER_SECOND;
use anyhow::{bail, ensure, Context, Result};
use std::{fs, path::Path};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileKind {
    /// Raw sectors, little-endian audio.
    Binary,
    /// Raw sectors, big-endian audio.
    Motorola,
    Wave,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrackMode {
    Audio,
    /// MODE1/2048: user data only.
    Mode1Cooked,
    /// MODE1/2352: complete sectors.
    Mode1Raw,
}

impl TrackMode {
    pub fn sector_size(self) -> u64 {
        match self {
            Self::Mode1Cooked => crate::DATA_SECTOR as u64,
            Self::Audio | Self::Mode1Raw => crate::RAW_SECTOR as u64,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CueFile {
    pub filename: String,
    pub kind: FileKind,
}

/// A sector within one of the sheet's files.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Position {
    pub file: usize,
    pub sector: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CueTrack {
    pub number: u32,
    pub mode: TrackMode,
    /// Silence before the track that is not stored in any file.
    pub pregap: u32,
    /// Silence after the track that is not stored in any file.
    pub postgap: u32,
    pub index0: Option<Position>,
    pub index1: Position,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CueSheet {
    pub files: Vec<CueFile>,
    pub tracks: Vec<CueTrack>,
}

struct OpenTrack {
    number: u32,
    mode: TrackMode,
    pregap: u32,
    postgap: u32,
    index0: Option<Position>,
    index1: Option<Position>,
}

impl OpenTrack {
    fn close(self) -> Result<CueTrack> {
        Ok(CueTrack {
            number: self.number,
            mode: self.mode,
            pregap: self.pregap,
            postgap: self.postgap,
            index0: self.index0,
            index1: self
                .index1
                .with_context(|| format!("Track {:02} has no INDEX 01", self.number))?,
        })
    }
}

fn time(text: &str) -> Result<u32> {
    let parts: Vec<u32> = text
        .split(':')
        .map(|part| part.parse::<u32>())
        .collect::<Result<_, _>>()
        .with_context(|| format!("Invalid time '{text}'"))?;
    let [minutes, seconds, sectors] = parts[..] else {
        bail!("Invalid time '{text}': expected mm:ss:ff");
    };
    ensure!(
        minutes < 1000 && seconds < 60 && sectors < SECTORS_PER_SECOND,
        "Invalid time '{text}'"
    );
    Ok((minutes * 60 + seconds) * SECTORS_PER_SECOND + sectors)
}

/// `FILE "name with spaces.bin" BINARY`; quotes are optional.
fn file_line(rest: &str) -> Result<CueFile> {
    let rest = rest.trim();
    let (filename, kind) = if let Some(quoted) = rest.strip_prefix('"') {
        quoted.split_once('"').context("Unterminated filename")?
    } else {
        rest.rsplit_once(char::is_whitespace).context("FILE has no type")?
    };
    let kind = match kind.trim().to_ascii_uppercase().as_str() {
        "BINARY" => FileKind::Binary,
        "MOTOROLA" => FileKind::Motorola,
        "WAVE" => FileKind::Wave,
        other => bail!("'{filename}' is {other}; only BIN, ISO and WAV tracks can be converted"),
    };
    ensure!(!filename.trim().is_empty(), "FILE has an empty name");
    Ok(CueFile { filename: filename.trim().to_owned(), kind })
}

impl CueSheet {
    pub fn parse_file(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        let bytes = fs::read(path).with_context(|| format!("Read {}", path.display()))?;
        ensure!(bytes.len() < 1024 * 1024, "The CUE file is too large");
        // Sheets made by older Windows tools are often not UTF-8. Those bytes
        // only matter in filenames, which are ASCII in nearly every case.
        let text = match String::from_utf8(bytes) {
            Ok(text) => text,
            Err(error) => error.into_bytes().iter().map(|b| char::from(*b)).collect(),
        };
        Self::parse(&text)
    }

    pub fn parse(text: &str) -> Result<Self> {
        let mut sheet = CueSheet::default();
        let mut open: Option<OpenTrack> = None;
        for (index, line) in text.trim_start_matches('\u{feff}').lines().enumerate() {
            let line = line.trim();
            let (command, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
            (|| -> Result<()> {
                match command.to_ascii_uppercase().as_str() {
                    "FILE" => sheet.files.push(file_line(rest)?),
                    "TRACK" => {
                        ensure!(!sheet.files.is_empty(), "TRACK appears before FILE");
                        if let Some(track) = open.take() {
                            sheet.tracks.push(track.close()?);
                        }
                        let (number, mode) =
                            rest.trim().split_once(char::is_whitespace).context("Incomplete TRACK")?;
                        let number: u32 = number.parse().context("Invalid track number")?;
                        ensure!(
                            (1..=99).contains(&number)
                                && sheet.tracks.last().map_or(true, |last| last.number < number),
                            "Track numbers must increase from 01 to 99"
                        );
                        let mode = match mode.trim().to_ascii_uppercase().as_str() {
                            "AUDIO" => TrackMode::Audio,
                            "MODE1/2048" => TrackMode::Mode1Cooked,
                            "MODE1/2352" => TrackMode::Mode1Raw,
                            other => bail!("Track {number:02} uses {other}, which PC Engine discs do not"),
                        };
                        open = Some(OpenTrack { number, mode, pregap: 0, postgap: 0, index0: None, index1: None });
                    }
                    "INDEX" => {
                        let track = open.as_mut().context("INDEX appears before TRACK")?;
                        let (number, at) =
                            rest.trim().split_once(char::is_whitespace).context("Incomplete INDEX")?;
                        let position = Position { file: sheet.files.len() - 1, sector: time(at.trim())? };
                        match number.parse::<u32>().context("Invalid index number")? {
                            0 => track.index0 = Some(position),
                            1 => {
                                ensure!(
                                    track.index0.map_or(true, |start| start <= position),
                                    "INDEX 01 comes before INDEX 00"
                                );
                                track.index1 = Some(position);
                            }
                            _ => {} // Later indexes subdivide a track; the console does not use them.
                        }
                    }
                    "PREGAP" => open.as_mut().context("PREGAP appears before TRACK")?.pregap = time(rest.trim())?,
                    "POSTGAP" => open.as_mut().context("POSTGAP appears before TRACK")?.postgap = time(rest.trim())?,
                    _ => {} // Titles, catalogue numbers, flags and remarks.
                }
                Ok(())
            })()
            .with_context(|| format!("Line {}", index + 1))?;
        }
        if let Some(track) = open.take() {
            sheet.tracks.push(track.close()?);
        }
        ensure!(!sheet.tracks.is_empty(), "The CUE sheet has no tracks");
        for pair in sheet.tracks.windows(2) {
            ensure!(
                pair[1].index0.unwrap_or(pair[1].index1) > pair[0].index1,
                "Track {:02} does not start after track {:02}",
                pair[1].number,
                pair[0].number
            );
        }
        Ok(sheet)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_multi_file_and_single_file_sheets() {
        let sheet = CueSheet::parse(
            "\u{feff}REM GENRE Game\r\nCATALOG 000\r\nfile \"A \u{e9} (Track 1).bin\" binary\r\n  TRACK 01 AUDIO\r\n    INDEX 01 00:00:00\r\nFILE two.bin BINARY\r\n  TRACK 02 MODE1/2352\r\n    INDEX 00 00:00:00\r\n    INDEX 01 00:03:00\r\n",
        )
        .unwrap();
        assert_eq!(sheet.files[0].filename, "A \u{e9} (Track 1).bin");
        assert_eq!(sheet.files[1].filename, "two.bin");
        assert_eq!(sheet.tracks[1].index1, Position { file: 1, sector: 225 });
        let sheet = CueSheet::parse(
            "FILE \"all.bin\" BINARY\nTRACK 01 AUDIO\nINDEX 01 00:00:00\nTRACK 02 MODE1/2048\nPREGAP 00:02:00\nINDEX 01 03:25:74\n",
        )
        .unwrap();
        assert_eq!(sheet.tracks[1].pregap, 150);
        assert_eq!(sheet.tracks[1].index1.sector, (3 * 60 + 25) * 75 + 74);
    }

    #[test]
    fn a_pregap_may_end_the_previous_file() {
        let sheet = CueSheet::parse(
            "FILE \"1.wav\" WAVE\nTRACK 01 AUDIO\nINDEX 01 00:00:00\nTRACK 02 AUDIO\nINDEX 00 00:10:00\nFILE \"2.wav\" WAVE\nINDEX 01 00:00:00\n",
        )
        .unwrap();
        assert_eq!(sheet.tracks[1].index0, Some(Position { file: 0, sector: 750 }));
        assert_eq!(sheet.tracks[1].index1, Position { file: 1, sector: 0 });
    }

    #[test]
    fn explains_unusable_sheets() {
        for (text, expected) in [
            ("", "no tracks"),
            ("TRACK 01 AUDIO\nINDEX 01 00:00:00", "before FILE"),
            ("FILE \"a.mp3\" MP3\n", "MP3"),
            ("FILE \"a.bin\" BINARY\nTRACK 01 AUDIO\n", "no INDEX 01"),
            ("FILE \"a.bin\" BINARY\nTRACK 01 MODE2/2352\nINDEX 01 00:00:00", "MODE2/2352"),
            ("FILE \"a.bin\" BINARY\nTRACK 01 AUDIO\nINDEX 01 00:61:00", "Invalid time"),
            ("FILE \"a.bin\" BINARY\nTRACK 01 AUDIO\nINDEX 01 00:02:00\nTRACK 02 AUDIO\nINDEX 01 00:01:00", "does not start after"),
        ] {
            let error = format!("{:#}", CueSheet::parse(text).unwrap_err());
            assert!(error.contains(expected), "{expected}: {error}");
        }
    }
}
