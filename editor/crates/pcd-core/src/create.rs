//! Converting a CUE sheet and its tracks into one archive.
use crate::{
    archive::{pack_packets, put_varint, DiscInfo},
    cipher,
    disc::{Disc, CD_RATE},
    resample::{Resampler, AFTER, BEFORE},
    ARCH, BIOS_SIZE, DATA_SECTOR, END_OF_SECTIONS, MAGIC, OPUS_RATE, PACKETS_PER_CHUNK, PACKET_SAMPLES, SECTORS_PER_DATA_CHUNK, SECTORS_PER_SECOND,
    SILENT_PACKET,
};
use anyhow::{ensure, Context, Result};
use std::{
    fs::{self, OpenOptions},
    io::{BufWriter, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

/// Matches the rate the older converter uses for the same archives.
pub const DEFAULT_AUDIO_BITRATE: i32 = 192_000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LzLevel {
    Fast,
    #[default]
    Default,
    Maximum,
}

pub struct CreateOptions<'a> {
    /// Exactly one CUE sheet or CHD image: multi-disc archives are not supported.
    pub cue_paths: &'a [PathBuf],
    pub out_path: &'a Path,
    /// Super System Card image.
    pub super_bios: &'a Path,
    /// Original System Card image.
    pub syscard: &'a Path,
    /// Any nonzero value; it is stored in the archive.
    pub arch_key: u32,
    pub lz_level: LzLevel,
    pub progress: Option<&'a dyn Fn(&str)>,
}

/// About how large the archive of a disc will be, from its track list alone. Data
/// is counted uncompressed, so archives normally turn out smaller.
pub fn estimated_size(path: &Path, audio_bitrate: i32) -> Result<u64> {
    let disc = Disc::open(path)?;
    let music: u64 = disc.info.tracks.iter().filter(|track| track.is_audio).map(|track| u64::from(track.length)).sum();
    let data = u64::from(disc.data_sectors()) * DATA_SECTOR as u64;
    Ok(2 * BIOS_SIZE as u64 + data + music * audio_bitrate as u64 / 8 / u64::from(SECTORS_PER_SECOND))
}

fn read_card(path: &Path, label: &str) -> Result<Vec<u8>> {
    let bytes = fs::read(path).with_context(|| format!("Read {label} {}", path.display()))?;
    ensure!(bytes.len() == BIOS_SIZE, "{label}: expected 256 KiB, found {} bytes", bytes.len());
    Ok(bytes)
}

fn compress(data: &[u8], level: LzLevel) -> Result<Vec<u8>> {
    use lz4::block::CompressionMode::{FAST, HIGHCOMPRESSION};
    let mode = match level {
        LzLevel::Fast => FAST(1),
        LzLevel::Default => HIGHCOMPRESSION(9),
        LzLevel::Maximum => HIGHCOMPRESSION(12),
    };
    lz4::block::compress(data, Some(mode), false).context("Compress data track")
}

/// Everything before the first chunk. Its size does not depend on the values.
struct Header<'a> {
    info: &'a DiscInfo,
    data_sectors: u32,
    data_chunks: usize,
    offsets: &'a [u32],
    audio_samples: u32,
    encoder_delay: u32,
    super_bios: &'a [u8],
    syscard: &'a [u8],
}

impl Header<'_> {
    fn to_bytes(&self, key: u32) -> Vec<u8> {
        fn section(out: &mut Vec<u8>, tag: &[u8; 4], payload: &[u8]) {
            out.extend_from_slice(tag);
            out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
            out.extend_from_slice(payload);
        }
        let scrambled = |mut payload: Vec<u8>, stored: usize| {
            cipher::apply(&mut payload, key, stored as u32);
            payload
        };
        let mut out = MAGIC.to_vec();
        section(&mut out, b"arch", ARCH);
        let table = self.info.to_bytes();
        let stored = table.len() + 4;
        let mut table = scrambled(table, stored);
        table.extend_from_slice(&key.to_le_bytes());
        section(&mut out, b"info", &table);
        let counts = [
            self.data_sectors,
            SECTORS_PER_DATA_CHUNK,
            self.data_chunks as u32,
            (self.offsets.len() - 1 - self.data_chunks) as u32,
        ];
        let chunks: Vec<u8> = counts.iter().chain(self.offsets).flat_map(|n| n.to_le_bytes()).collect();
        let mut silence = [self.audio_samples, self.encoder_delay].iter().flat_map(|n| n.to_le_bytes()).collect::<Vec<u8>>();
        put_varint(&mut silence, PACKETS_PER_CHUNK);
        silence.extend([SILENT_PACKET.len() as u8; PACKETS_PER_CHUNK]);
        silence.extend(SILENT_PACKET.repeat(PACKETS_PER_CHUNK));
        for (tag, payload) in [
            (b"offs", chunks),
            (b"audz", silence),
            (b"bio2", self.syscard.to_vec()),
            (b"bios", self.super_bios.to_vec()),
        ] {
            let stored = payload.len();
            section(&mut out, tag, &scrambled(payload, stored));
        }
        out.extend_from_slice(&END_OF_SECTIONS);
        out
    }
}

/// Produces the audio chunks of a disc in order.
struct AudioEncoder {
    opus: opus::Encoder,
    resampler: Resampler,
    delay: usize,
    /// Silent packets fed to the encoder since the last sound. A fresh encoder
    /// is in the same state as one that has already gone quiet.
    quiet: usize,
}

impl AudioEncoder {
    fn new(bitrate: i32) -> Result<Self> {
        let mut opus = opus::Encoder::new(OPUS_RATE as u32, opus::Channels::Stereo, opus::Application::Audio)?;
        opus.set_bitrate(opus::Bitrate::Bits(bitrate))?;
        let delay = usize::try_from(opus.get_lookahead()?)?;
        Ok(Self { opus, resampler: Resampler::new(CD_RATE, OPUS_RATE), delay, quiet: PACKETS_PER_CHUNK })
    }

    /// Encode one second, or fewer packets at the end of the disc. `None` means
    /// the shared silent second can be played instead.
    ///
    /// The encoder runs on across chunk boundaries. Restarting it every second,
    /// or cutting a chunk while the encoder still holds delayed samples, is
    /// audible as clicks.
    fn second(&mut self, disc: &mut Disc, index: usize, packets: usize) -> Result<Option<Vec<u8>>> {
        let (mut left, mut right) = (vec![0.0; CD_RATE + BEFORE + AFTER], vec![0.0; CD_RATE + BEFORE + AFTER]);
        let first = (index * CD_RATE) as i64 - BEFORE as i64;
        let sound = disc.read_audio(first, &mut left, &mut right)?;
        if !sound && self.quiet > 0 && packets == PACKETS_PER_CHUNK {
            self.quiet += packets;
            return Ok(None);
        }
        let mut channels = [vec![0.0; OPUS_RATE], vec![0.0; OPUS_RATE]];
        if sound {
            self.resampler.run(&left, &mut channels[0]);
            self.resampler.run(&right, &mut channels[1]);
        }
        let mut encoded = Vec::with_capacity(packets);
        for packet in 0..packets {
            let span = packet * PACKET_SAMPLES..(packet + 1) * PACKET_SAMPLES;
            let frame: Vec<f32> = channels[0][span.clone()].iter().zip(&channels[1][span]).flat_map(|(l, r)| [*l, *r]).collect();
            self.quiet = if frame.iter().all(|sample| *sample == 0.0) { self.quiet + 1 } else { 0 };
            encoded.push(self.opus.encode_vec_float(&frame, 4000)?);
        }
        Ok(Some(pack_packets(&encoded)))
    }
}

/// Convert at the default audio quality.
pub fn create_pecd(options: CreateOptions<'_>) -> Result<()> {
    create_with_bitrate(options, DEFAULT_AUDIO_BITRATE)
}

pub fn create_with_bitrate(options: CreateOptions<'_>, audio_bitrate: i32) -> Result<()> {
    let report = |message: &str| {
        if let Some(progress) = options.progress {
            progress(message);
        }
    };
    let [cue] = options.cue_paths else {
        anyhow::bail!("Select one CUE sheet; archives with several discs are not supported");
    };
    ensure!(options.arch_key != 0, "The archive key must not be zero");
    let super_bios = read_card(options.super_bios, "Super System Card")?;
    let syscard = read_card(options.syscard, "System Card")?;
    let mut disc = Disc::open(cue)?;
    report("track layout read");

    let data_sectors = disc.data_sectors();
    let data_chunks = data_sectors.div_ceil(SECTORS_PER_DATA_CHUNK) as usize;
    let mut encoder = AudioEncoder::new(audio_bitrate)?;
    let encoder_delay = encoder.delay as u32;
    let samples = disc.info.sectors() as usize * (OPUS_RATE / SECTORS_PER_SECOND as usize) + encoder.delay;
    let packets = samples.div_ceil(PACKET_SAMPLES);
    let audio_chunks = packets.div_ceil(PACKETS_PER_CHUNK);

    let mut offsets = vec![0u32; data_chunks + audio_chunks + 1];
    let info = disc.info.clone();
    let header = |offsets: &[u32]| {
        Header {
            info: &info, data_sectors, data_chunks, offsets,
            audio_samples: samples as u32, encoder_delay,
            super_bios: &super_bios, syscard: &syscard,
        }
        .to_bytes(options.arch_key)
    };
    let file = OpenOptions::new()
        .write(true).create(true).truncate(true)
        .open(options.out_path)
        .with_context(|| format!("Create {}", options.out_path.display()))?;
    let mut out = BufWriter::with_capacity(1024 * 1024, file);
    // Offsets are only known at the end, so reserve the header and return to it.
    let placeholder = header(&offsets);
    out.write_all(&placeholder)?;
    let mut position = placeholder.len() as u64;
    let mut append = |out: &mut BufWriter<_>, slot: usize, key: u32, mut chunk: Vec<u8>| -> Result<()> {
        offsets[slot] = u32::try_from(position).context("The disc is too large for one archive")?;
        cipher::apply(&mut chunk, options.arch_key, key);
        out.write_all(&chunk).context("Write the archive")?;
        position += chunk.len() as u64;
        offsets[slot + 1] = u32::try_from(position).context("The disc is too large for one archive")?;
        Ok(())
    };

    report("encoding data tracks");
    for index in 0..data_chunks {
        let first = index as u32 * SECTORS_PER_DATA_CHUNK;
        let sectors = (data_sectors - first).min(SECTORS_PER_DATA_CHUNK);
        let chunk = compress(&disc.read_data(first, sectors)?, options.lz_level)?;
        append(&mut out, index, cipher::data_chunk_key(index), chunk)?;
    }
    report("encoded data tracks");
    report("encoding audio tracks");
    for index in 0..audio_chunks {
        let count = (packets - index * PACKETS_PER_CHUNK).min(PACKETS_PER_CHUNK);
        let chunk = encoder.second(&mut disc, index, count)?.unwrap_or_default();
        append(&mut out, data_chunks + index, cipher::audio_chunk_key(index), chunk)?;
    }
    report("encoded audio tracks");
    report("writing archive header");
    let finished = header(&offsets);
    debug_assert_eq!(finished.len(), placeholder.len());
    out.seek(SeekFrom::Start(0))?;
    out.write_all(&finished)?;
    out.flush().context("Write the archive")?;
    report("done");
    Ok(())
}
