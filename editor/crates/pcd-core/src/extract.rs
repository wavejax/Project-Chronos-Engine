//! Turning an archive back into a BIN/CUE pair, for checking conversions.
use crate::{
    archive::PcdArchive,
    disc::CD_RATE,
    resample::{Resampler, AFTER, BEFORE},
    DATA_SECTOR, OPUS_RATE, PACKET_SAMPLES, RAW_SECTOR, SECTORS_PER_SECOND,
};
use anyhow::{ensure, Context, Result};
use std::{
    fmt::Write as _,
    fs,
    path::{Path, PathBuf},
};

pub struct ExtractOptions<'a> {
    pub input: &'a Path,
    pub out_dir: &'a Path,
    /// Keep silent pregaps in the BIN instead of describing them in the CUE.
    pub write_empty: bool,
    /// Also save the raw Opus packets of every second.
    pub dump: bool,
    pub progress: Option<&'a dyn Fn(&str)>,
}

#[derive(Debug)]
pub struct ExtractedDisc {
    pub bin: PathBuf,
    pub cue: PathBuf,
}

fn timestamp(sectors: u32) -> String {
    let seconds = sectors / SECTORS_PER_SECOND;
    format!("{:02}:{:02}:{:02}", seconds / 60, seconds % 60, sectors % SECTORS_PER_SECOND)
}

/// The whole disc's audio at 44.1 kHz, as interleaved little-endian PCM.
fn decode_audio(archive: &PcdArchive, sectors: u32, dump: Option<&Path>) -> Result<Vec<u8>> {
    let mut decoder = opus::Decoder::new(OPUS_RATE as u32, opus::Channels::Stereo)?;
    let mut channels = [Vec::new(), Vec::new()];
    for index in 0..archive.audio_chunks() {
        for (n, packet) in archive.audio_chunk(index)?.iter().enumerate() {
            if let Some(directory) = dump {
                fs::write(directory.join(format!("audio-{index:04}-{n:02}.opus")), packet)?;
            }
            let mut frame = [0f32; PACKET_SAMPLES * 2];
            let count = decoder.decode_float(packet, &mut frame, false)?;
            ensure!(count == PACKET_SAMPLES, "Unexpected audio packet duration");
            for pair in frame.chunks_exact(2) {
                channels[0].push(pair[0]);
                channels[1].push(pair[1]);
            }
        }
    }
    let delay = archive.encoder_delay() as usize;
    let seconds = sectors.div_ceil(SECTORS_PER_SECOND) as usize;
    let resampler = Resampler::new(OPUS_RATE, CD_RATE);
    let mut pcm = vec![0; sectors as usize * RAW_SECTOR];
    for (channel, samples) in channels.iter().enumerate() {
        for second in 0..seconds {
            let start = (delay + second * OPUS_RATE) as i64 - BEFORE as i64;
            let input: Vec<f32> = (start..start + (OPUS_RATE + BEFORE + AFTER) as i64)
                .map(|n| usize::try_from(n).ok().and_then(|n| samples.get(n).copied()).unwrap_or(0.0))
                .collect();
            let mut output = vec![0.0; CD_RATE];
            resampler.run(&input, &mut output);
            for (n, sample) in output.iter().enumerate() {
                let at = (second * CD_RATE + n) * 4 + channel * 2;
                if let Some(bytes) = pcm.get_mut(at..at + 2) {
                    bytes.copy_from_slice(&((sample * 32768.0).round().clamp(-32768.0, 32767.0) as i16).to_le_bytes());
                }
            }
        }
    }
    Ok(pcm)
}

/// Data sectors are rebuilt with their sync pattern and address. Their error
/// correction bytes are left empty: the archive does not contain them.
pub fn extract_pecd(options: ExtractOptions<'_>) -> Result<Vec<ExtractedDisc>> {
    let report = |message: &str| {
        if let Some(progress) = options.progress {
            progress(message);
        }
    };
    let archive = PcdArchive::open(options.input)?;
    ensure!(archive.info().len() == 1, "Archives with several discs are not supported");
    let info = &archive.info()[0];
    fs::create_dir_all(options.out_dir)?;
    report("decoding audio");
    let audio = decode_audio(&archive, info.sectors(), options.dump.then_some(options.out_dir))?;
    report("decoding data");
    let mut data = Vec::new();
    for index in 0..archive.data_chunks() {
        data.extend(archive.data_chunk(index)?);
    }
    let mut stored = data.chunks_exact(DATA_SECTOR);
    let name = options.input.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let (mut bin, mut cue, mut position) = (Vec::new(), format!("FILE \"{name}.bin\" BINARY\n"), 0u32);
    for (index, track) in info.tracks.iter().enumerate() {
        let mode = if track.is_audio { "AUDIO" } else { "MODE1/2352" };
        writeln!(cue, "  TRACK {:02} {mode}", index + 1)?;
        if track.pregap > 0 && options.write_empty {
            writeln!(cue, "    INDEX 00 {}", timestamp(position))?;
            let from = (track.offset - track.pregap) as usize * RAW_SECTOR;
            bin.extend_from_slice(&audio[from..track.offset as usize * RAW_SECTOR]);
            position += track.pregap;
        } else if track.pregap > 0 {
            writeln!(cue, "    PREGAP {}", timestamp(track.pregap))?;
        }
        writeln!(cue, "    INDEX 01 {}", timestamp(position))?;
        position += track.length;
        for sector in track.offset..track.offset + track.length {
            if track.is_audio {
                let from = sector as usize * RAW_SECTOR;
                bin.extend_from_slice(&audio[from..from + RAW_SECTOR]);
                continue;
            }
            let mut raw = [0; RAW_SECTOR];
            raw[1..11].fill(0xff);
            let bcd = |n: u32| (n / 10 * 16 + n % 10) as u8;
            let address = sector + 2 * SECTORS_PER_SECOND;
            raw[12] = bcd(address / SECTORS_PER_SECOND / 60);
            raw[13] = bcd(address / SECTORS_PER_SECOND % 60);
            raw[14] = bcd(address % SECTORS_PER_SECOND);
            raw[15] = 1;
            raw[16..16 + DATA_SECTOR].copy_from_slice(stored.next().context("Data track is incomplete")?);
            bin.extend_from_slice(&raw);
        }
    }
    let disc = ExtractedDisc {
        bin: options.out_dir.join(format!("{name}.bin")),
        cue: options.out_dir.join(format!("{name}.cue")),
    };
    fs::write(&disc.bin, bin)?;
    fs::write(&disc.cue, cue)?;
    report("done");
    Ok(vec![disc])
}
