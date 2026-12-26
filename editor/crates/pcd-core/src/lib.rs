//! Independent reader and writer for the PC Engine Mini CD archive (`.pcd`).
//! The format and how it was established are described in `README.md`.
mod archive;
mod chd_image;
mod cipher;
pub mod create;
pub mod cue;
mod disc;
mod extract;
mod resample;

pub use chd_image::chd_checksum;
pub use archive::{read_bios, Bios, DiscInfo, PcdArchive, TrackInfo};
pub use create::{create_pecd, estimated_size, CreateOptions};
pub use extract::{extract_pecd, ExtractOptions, ExtractedDisc};

/// CD sectors (also called frames) per second.
pub const SECTORS_PER_SECOND: u32 = 75;
/// Bytes of user data in one data sector.
pub const DATA_SECTOR: usize = 2048;
/// Bytes in one raw or audio sector.
pub const RAW_SECTOR: usize = 2352;

pub(crate) const MAGIC: &[u8; 8] = b"\0\0\0\0PECD";
pub(crate) const ARCH: &[u8] = b"tg16cd\0";
/// An empty tag closes the section list. The console reads tags until it.
pub(crate) const END_OF_SECTIONS: [u8; 4] = [0; 4];
pub(crate) const BIOS_SIZE: usize = 256 * 1024;
pub(crate) const SECTORS_PER_DATA_CHUNK: u32 = 128;
pub(crate) const OPUS_RATE: usize = 48_000;
pub(crate) const PACKET_SAMPLES: usize = 960;
pub(crate) const PACKETS_PER_CHUNK: usize = 50;
/// A 20 ms stereo full-band Opus frame of digital silence.
pub(crate) const SILENT_PACKET: [u8; 3] = [0xfc, 0xff, 0xfe];
