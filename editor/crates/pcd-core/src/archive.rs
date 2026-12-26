//! Reading archives, whether written by this crate or found on a console.
use crate::{cipher, BIOS_SIZE, DATA_SECTOR, END_OF_SECTIONS, MAGIC, PACKETS_PER_CHUNK, SILENT_PACKET};
use anyhow::{bail, ensure, Context, Result};
use std::{
    fs::File,
    io::{BufReader, Read, Seek, SeekFrom},
    path::Path,
};

const AUDIO_FLAG: u32 = 1 << 31;

/// Lengths and positions are in sectors; `offset` is where index 01 starts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrackInfo {
    pub is_audio: bool,
    pub pregap: u32,
    pub offset: u32,
    pub length: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DiscInfo {
    pub tracks: Vec<TrackInfo>,
}

impl DiscInfo {
    pub fn sectors(&self) -> u32 {
        self.tracks.last().map_or(0, |track| track.offset + track.length)
    }

    pub(crate) fn to_bytes(&self) -> Vec<u8> {
        let words = self.tracks.iter().flat_map(|track| {
            let flag = if track.is_audio { AUDIO_FLAG } else { 0 };
            [track.pregap | flag, track.offset, track.length]
        });
        std::iter::once(self.tracks.len() as u32).chain(words).flat_map(u32::to_le_bytes).collect()
    }

    fn from_bytes(bytes: &[u8]) -> Result<Self> {
        let words = words(bytes);
        ensure!(
            !words.is_empty() && bytes.len() % 4 == 0 && words.len() == 1 + 3 * words[0] as usize,
            "Invalid track table"
        );
        let tracks: Vec<TrackInfo> = words[1..]
            .chunks_exact(3)
            .map(|w| TrackInfo { is_audio: w[0] & AUDIO_FLAG != 0, pregap: w[0] & !AUDIO_FLAG, offset: w[1], length: w[2] })
            .collect();
        ensure!(!tracks.is_empty(), "The archive has no tracks");
        Ok(Self { tracks })
    }
}

fn words(bytes: &[u8]) -> Vec<u32> {
    bytes.chunks_exact(4).map(|word| u32::from_le_bytes(word.try_into().unwrap())).collect()
}

/// The track table is scrambled with the archive key, which follows it in
/// clear. Tables without a trailing key belong to unscrambled archives.
fn read_info(bytes: &[u8]) -> Result<(DiscInfo, u32)> {
    if let Ok(info) = DiscInfo::from_bytes(bytes) {
        return Ok((info, 0));
    }
    ensure!(bytes.len() > 4, "Invalid track table");
    let (table, key) = bytes.split_at(bytes.len() - 4);
    let key = u32::from_le_bytes(key.try_into().unwrap());
    let mut table = table.to_vec();
    cipher::apply(&mut table, key, bytes.len() as u32);
    Ok((DiscInfo::from_bytes(&table)?, key))
}

pub(crate) fn put_varint(out: &mut Vec<u8>, mut value: usize) {
    while value >= 0x80 {
        out.push(value as u8 | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

fn take_varint(bytes: &mut &[u8]) -> Result<usize> {
    let mut value = 0;
    for shift in [0, 7, 14] {
        let (&byte, rest) = bytes.split_first().context("Truncated audio chunk")?;
        *bytes = rest;
        value |= usize::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Ok(value);
        }
    }
    bail!("Invalid packet length");
}

pub(crate) fn pack_packets(packets: &[Vec<u8>]) -> Vec<u8> {
    let mut out = Vec::with_capacity(8 + packets.iter().map(|p| p.len() + 2).sum::<usize>());
    put_varint(&mut out, packets.len());
    packets.iter().for_each(|packet| put_varint(&mut out, packet.len()));
    packets.iter().for_each(|packet| out.extend_from_slice(packet));
    out
}

fn unpack_packets(mut bytes: &[u8]) -> Result<Vec<Vec<u8>>> {
    let count = take_varint(&mut bytes)?;
    ensure!(count <= 1000, "Invalid packet count");
    let lengths = (0..count).map(|_| take_varint(&mut bytes)).collect::<Result<Vec<_>>>()?;
    ensure!(lengths.iter().sum::<usize>() == bytes.len(), "Audio chunk has the wrong length");
    Ok(lengths
        .into_iter()
        .map(|length| {
            let (packet, rest) = bytes.split_at(length);
            bytes = rest;
            packet.to_vec()
        })
        .collect())
}

struct Header {
    key: u32,
    info: Vec<DiscInfo>,
    offsets: Vec<u32>,
    data_sectors: u32,
    sectors_per_chunk: u32,
    data_chunks: usize,
    audio_samples: u32,
    encoder_delay: u32,
    bios: Option<Vec<u8>>,
    bios2: Option<Vec<u8>>,
}

/// Pass every section to `visit` until it returns false or the list ends.
/// Returns how much of the archive was read.
fn read_sections(mut reader: impl Read, mut visit: impl FnMut(&[u8; 4], Vec<u8>) -> Result<bool>) -> Result<u64> {
    let mut magic = [0; 8];
    reader.read_exact(&mut magic).context("The archive is empty")?;
    ensure!(&magic == MAGIC, "Not a PC Engine CD archive");
    let mut position = 8u64;
    loop {
        let (mut tag, mut length) = ([0; 4], [0; 4]);
        reader.read_exact(&mut tag).context("Truncated archive header")?;
        position += 4;
        if tag == END_OF_SECTIONS {
            return Ok(position);
        }
        // Tags are text, padded with spaces if short; chunk data practically never is.
        ensure!(tag.iter().all(|byte| matches!(byte, b' '..=b'~')), "The archive's section list is not closed");
        reader.read_exact(&mut length).context("Truncated archive header")?;
        let length = u32::from_le_bytes(length);
        ensure!(length <= 16 * 1024 * 1024, "Invalid archive section");
        let mut bytes = Vec::new();
        reader.by_ref().take(u64::from(length)).read_to_end(&mut bytes)?;
        ensure!(bytes.len() == length as usize, "Truncated archive header");
        position += 4 + u64::from(length);
        if !visit(&tag, bytes)? {
            return Ok(position);
        }
    }
}

fn read_header(reader: impl Read) -> Result<Header> {
    let mut header = Header {
        key: 0, info: Vec::new(), offsets: Vec::new(), data_sectors: 0, sectors_per_chunk: 0,
        data_chunks: 0, audio_samples: 0, encoder_delay: 0, bios: None, bios2: None,
    };
    let position = read_sections(reader, |tag, mut bytes| {
        if tag == b"info" {
            let (info, key) = read_info(&bytes)?;
            header.info.push(info);
            header.key = key;
            return Ok(true);
        }
        if tag == b"arch" {
            ensure!(bytes.starts_with(b"tg16cd"), "This archive is for a different console");
            return Ok(true);
        }
        let length = bytes.len() as u32;
        cipher::apply(&mut bytes, header.key, length);
        match tag {
            b"offs" => {
                let values = words(&bytes);
                ensure!(values.len() >= 5, "Invalid chunk table");
                (header.data_sectors, header.sectors_per_chunk) = (values[0], values[1]);
                header.data_chunks = values[2] as usize;
                header.offsets = values[4..].to_vec();
                ensure!(
                    header.offsets.len() == header.data_chunks + values[3] as usize + 1
                        && header.offsets.windows(2).all(|pair| pair[0] <= pair[1])
                        && (1..=4096).contains(&header.sectors_per_chunk),
                    "Invalid chunk table"
                );
            }
            b"audz" => {
                let values = words(&bytes);
                ensure!(values.len() >= 2, "Invalid audio description");
                (header.audio_samples, header.encoder_delay) = (values[0], values[1]);
            }
            b"bios" => header.bios = Some(bytes),
            b"bio2" => header.bios2 = Some(bytes),
            _ => {} // Optional per-game patches found in some retail archives.
        }
        Ok(true)
    })?;
    ensure!(!header.info.is_empty(), "The archive has no track table");
    let first = *header.offsets.first().context("The archive has no chunk table")?;
    ensure!(u64::from(first) >= position, "The archive's chunks overlap its header");
    Ok(header)
}

/// The two System Card images stored in an archive.
#[derive(Debug, Default)]
pub struct Bios {
    /// Super System Card.
    pub bios: Option<Vec<u8>>,
    /// Original System Card.
    pub bios2: Option<Vec<u8>>,
}

/// Reads only as far as both images, so the source does not have to be seekable,
/// and nothing else in the archive has to be understood. The track table is still
/// checked, as it proves that the key is right.
pub fn read_bios(reader: impl Read) -> Result<Bios> {
    let (mut found, mut key) = (Bios::default(), 0);
    read_sections(BufReader::new(reader), |tag, mut bytes| {
        let image = match tag {
            b"info" => {
                key = read_info(&bytes)?.1;
                return Ok(true);
            }
            b"bios" => &mut found.bios,
            b"bio2" => &mut found.bios2,
            _ => return Ok(true),
        };
        ensure!(bytes.len() == BIOS_SIZE, "The archive contains an unusual BIOS size");
        cipher::apply(&mut bytes, key, BIOS_SIZE as u32);
        *image = Some(bytes);
        Ok(found.bios.is_none() || found.bios2.is_none())
    })?;
    Ok(found)
}

pub struct PcdArchive {
    file: File,
    header: Header,
}

impl PcdArchive {
    /// Reads and checks the header, including that no chunk is missing.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        let file = File::open(path).with_context(|| format!("Open {}", path.display()))?;
        let header = read_header(BufReader::new(&file))?;
        let end = u64::from(*header.offsets.last().unwrap());
        ensure!(file.metadata()?.len() >= end, "The archive is truncated");
        Ok(Self { file, header })
    }

    pub fn info(&self) -> &[DiscInfo] {
        &self.header.info
    }
    pub fn data_chunks(&self) -> usize {
        self.header.data_chunks
    }
    pub fn audio_chunks(&self) -> usize {
        self.header.offsets.len() - 1 - self.header.data_chunks
    }
    /// 48 kHz samples in the audio stream, including `encoder_delay`.
    pub fn audio_samples(&self) -> u32 {
        self.header.audio_samples
    }
    pub fn encoder_delay(&self) -> u32 {
        self.header.encoder_delay
    }

    fn chunk(&self, index: usize, key: u32) -> Result<Vec<u8>> {
        let (start, end) = (self.header.offsets[index], self.header.offsets[index + 1]);
        let mut bytes = vec![0; (end - start) as usize];
        let mut file = &self.file;
        file.seek(SeekFrom::Start(u64::from(start)))?;
        file.read_exact(&mut bytes)?;
        cipher::apply(&mut bytes, self.header.key, key);
        Ok(bytes)
    }

    /// Decompressed user data; the last chunk is usually shorter.
    pub fn data_chunk(&self, index: usize) -> Result<Vec<u8>> {
        ensure!(index < self.data_chunks(), "No data chunk {index}");
        let per_chunk = self.header.sectors_per_chunk;
        let sectors = self.header.data_sectors.saturating_sub(index as u32 * per_chunk).min(per_chunk);
        let size = sectors as usize * DATA_SECTOR;
        let bytes = self.chunk(index, cipher::data_chunk_key(index))?;
        let data = lz4::block::decompress(&bytes, Some(size as i32))
            .with_context(|| format!("Data chunk {index} is damaged"))?;
        ensure!(data.len() == size, "Data chunk {index} has the wrong length");
        Ok(data)
    }

    /// Opus packets for one second of the disc.
    pub fn audio_chunk(&self, index: usize) -> Result<Vec<Vec<u8>>> {
        ensure!(index < self.audio_chunks(), "No audio chunk {index}");
        let bytes = self.chunk(self.data_chunks() + index, cipher::audio_chunk_key(index))?;
        if bytes.is_empty() {
            return Ok(vec![SILENT_PACKET.to_vec(); PACKETS_PER_CHUNK]);
        }
        unpack_packets(&bytes).with_context(|| format!("Audio chunk {index} is damaged"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packet_lengths_match_recorded_encodings() {
        for (value, expected) in [
            (0usize, vec![0x00]), (127, vec![0x7f]), (128, vec![0x80, 1]), (255, vec![0xff, 1]),
            (256, vec![0x80, 2]), (862, vec![0xde, 6]), (1275, vec![0xfb, 9]),
        ] {
            let mut bytes = Vec::new();
            put_varint(&mut bytes, value);
            assert_eq!(bytes, expected);
            assert_eq!(take_varint(&mut &bytes[..]).unwrap(), value);
        }
        let packets = vec![vec![1; 300], vec![], vec![2; 5]];
        assert_eq!(unpack_packets(&pack_packets(&packets)).unwrap(), packets);
        assert!(unpack_packets(&[2, 5, 5, 0]).is_err());
        assert!(unpack_packets(&[]).is_err());
    }

    #[test]
    fn track_tables_round_trip_with_and_without_a_key() {
        let track = |is_audio, pregap, offset, length| TrackInfo { is_audio, pregap, offset, length };
        let info = DiscInfo { tracks: vec![track(true, 0, 0, 150), track(false, 225, 375, 37)] };
        let plain = info.to_bytes();
        assert_eq!(plain[..8], [2, 0, 0, 0, 0, 0, 0, 0x80]);
        assert_eq!(read_info(&plain).unwrap(), (info.clone(), 0));
        let mut stored = plain.clone();
        cipher::apply(&mut stored, 0x4348_524f, plain.len() as u32 + 4);
        stored.extend_from_slice(&0x4348_524fu32.to_le_bytes());
        assert_eq!(read_info(&stored).unwrap(), (info, 0x4348_524f));
        assert!(read_info(&stored[..20]).is_err());
    }

    #[test]
    fn unfamiliar_sections_are_skipped_but_the_list_must_be_closed() {
        let key = 0x4348_524fu32;
        let section = |tag: &[u8], mut payload: Vec<u8>, clear: &[u8]| {
            let length = (payload.len() + clear.len()) as u32;
            cipher::apply(&mut payload, key, length);
            [tag, &length.to_le_bytes(), &payload, clear].concat()
        };
        let tracks = DiscInfo { tracks: vec![TrackInfo { is_audio: false, pregap: 0, offset: 0, length: 9 }] };
        let start = [MAGIC.to_vec(), section(b"info", tracks.to_bytes(), &key.to_le_bytes()), section(b"x_1 ", vec![1, 2, 3], &[])].concat();
        // One data chunk and no sound.
        let chunks = |first: u32| {
            let table = [9, 128, 1, 0, first, first + 40];
            section(b"offs", table.iter().flat_map(|word: &u32| word.to_le_bytes()).collect(), &[])
        };
        let first = (start.len() + chunks(0).len() + END_OF_SECTIONS.len()) as u32;
        let closed = [start, chunks(first), END_OF_SECTIONS.to_vec()].concat();
        let header = read_header(&closed[..]).unwrap();
        assert_eq!((header.key, header.data_sectors, header.offsets), (key, 9, vec![first, first + 40]));
        assert_eq!(header.info, [tracks]);

        let chunk_data = [0xf0u8, 0x11, 0x82, 0x93, 4, 0, 0, 0, 1, 2, 3, 4];
        let open = [&closed[..closed.len() - END_OF_SECTIONS.len()], &chunk_data].concat();
        assert!(read_header(&open[..]).is_err());

        // The System Cards can be read whatever else an archive contains.
        let cards = [section(b"offs", vec![1; 6], &[]), section(b"bio2", vec![0x34; BIOS_SIZE], &[]), section(b"bios", vec![0x12; BIOS_SIZE], &[])];
        let unusual = [open[..open.len() - chunk_data.len()].to_vec(), cards.concat(), chunk_data.to_vec()].concat();
        assert!(read_header(&unusual[..]).is_err());
        let found = read_bios(&unusual[..]).unwrap();
        assert_eq!((found.bios.unwrap(), found.bios2.unwrap()), (vec![0x12; BIOS_SIZE], vec![0x34; BIOS_SIZE]));
    }
}
