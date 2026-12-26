//! Converts synthetic discs and checks everything the console reads back.
use pcd_core::{create::DEFAULT_AUDIO_BITRATE, create_pecd, estimated_size, extract_pecd, read_bios, CreateOptions, ExtractOptions, PcdArchive, TrackInfo};
use std::{
    fs,
    path::{Path, PathBuf},
};

const RAW: usize = 2352;

fn tone(sectors: usize, frequency: f64) -> Vec<u8> {
    (0..sectors * 588)
        .flat_map(|n| {
            [1.0, 2.1].map(|ratio| {
                (0.4 * (std::f64::consts::TAU * frequency * ratio * n as f64 / 44_100.0).sin() * 32_767.0) as i16
            })
        })
        .flat_map(i16::to_le_bytes)
        .collect()
}
fn quiet(sectors: usize) -> Vec<u8> {
    vec![0; sectors * RAW]
}
fn user_data(sectors: usize, seed: usize) -> Vec<u8> {
    (0..sectors * 2048).map(|i| ((i * 7 + i / 2048 * 13 + seed) % 251) as u8).collect()
}
fn raw_sectors(data: &[u8]) -> Vec<u8> {
    data.chunks(2048)
        .flat_map(|sector| {
            let mut raw = vec![0xaa; RAW]; // Headers and error correction must be ignored.
            raw[16..16 + 2048].copy_from_slice(sector);
            raw
        })
        .collect()
}
fn track(is_audio: bool, pregap: u32, offset: u32, length: u32) -> TrackInfo {
    TrackInfo { is_audio, pregap, offset, length }
}

struct Bench {
    dir: tempfile::TempDir,
}
impl Bench {
    fn new() -> Self {
        let dir = tempfile::Builder::new().prefix("pcd é ").tempdir().unwrap();
        fs::write(dir.path().join("super.bin"), vec![0x12; 262_144]).unwrap();
        fs::write(dir.path().join("system.bin"), vec![0x34; 262_144]).unwrap();
        Self { dir }
    }
    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }
    fn convert(&self, cue: &str, files: &[(&str, Vec<u8>)]) -> anyhow::Result<PathBuf> {
        for (name, bytes) in files {
            fs::write(self.path(name), bytes)?;
        }
        fs::write(self.path("disc.cue"), cue)?;
        let out = self.path("disc.pcd");
        create_pecd(CreateOptions {
            cue_paths: &[self.path("disc.cue")],
            out_path: &out,
            super_bios: &self.path("super.bin"),
            syscard: &self.path("system.bin"),
            arch_key: 0x4348_524f,
            lz_level: Default::default(),
            progress: None,
        })?;
        Ok(out)
    }
}

fn stored_data(archive: &PcdArchive) -> Vec<u8> {
    (0..archive.data_chunks()).flat_map(|n| archive.data_chunk(n).unwrap()).collect()
}
fn samples(bytes: &[u8]) -> Vec<f64> {
    bytes.chunks_exact(2).map(|b| f64::from(i16::from_le_bytes([b[0], b[1]]))).collect()
}
/// Energy of the difference relative to the original.
fn distortion(original: &[u8], decoded: &[u8]) -> f64 {
    let (a, b) = (samples(original), samples(decoded));
    assert_eq!(a.len(), b.len());
    let error: f64 = a.iter().zip(&b).map(|(x, y)| (x - y).powi(2)).sum();
    error / a.iter().map(|x| x * x).sum::<f64>()
}
fn is_silent(packets: &[Vec<u8>]) -> bool {
    packets.iter().all(|packet| packet == &[0xfc, 0xff, 0xfe])
}

/// Audio warning, data, music, a silent stretch, then the data copy.
fn typical_disc(bench: &Bench) -> (PathBuf, Vec<u8>, Vec<Vec<u8>>) {
    let (first, second) = (user_data(130, 9), user_data(20, 77));
    let music = [tone(150, 440.0), tone(190, 330.0), [tone(40, 700.0), quiet(300), tone(35, 500.0)].concat()];
    let cue = "FILE \"t1.bin\" BINARY\n  TRACK 01 AUDIO\n    INDEX 01 00:00:00\nFILE \"t2.bin\" BINARY\n  TRACK 02 MODE1/2352\n    INDEX 00 00:00:00\n    INDEX 01 00:03:00\nFILE \"t3.bin\" BINARY\n  TRACK 03 AUDIO\n    INDEX 00 00:00:00\n    INDEX 01 00:02:00\nFILE \"t4.bin\" BINARY\n  TRACK 04 AUDIO\n    INDEX 01 00:00:00\nFILE \"t5.bin\" BINARY\n  TRACK 05 MODE1/2352\n    INDEX 00 00:00:00\n    INDEX 01 00:02:00\n";
    let path = bench
        .convert(
            cue,
            &[
                ("t1.bin", music[0].clone()),
                ("t2.bin", [quiet(225), raw_sectors(&first)].concat()),
                ("t3.bin", [quiet(150), music[1].clone()].concat()),
                ("t4.bin", music[2].clone()),
                ("t5.bin", [quiet(150), raw_sectors(&second)].concat()),
            ],
        )
        .unwrap();
    (path, [first, second].concat(), music.to_vec())
}

#[test]
fn typical_disc_keeps_its_layout_data_and_sound() {
    let bench = Bench::new();
    let (path, data, music) = typical_disc(&bench);
    let archive = PcdArchive::open(&path).unwrap();
    assert_eq!(
        archive.info()[0].tracks,
        [track(true, 0, 0, 150), track(false, 225, 375, 130), track(true, 150, 655, 190), track(true, 0, 845, 375), track(false, 150, 1370, 20)]
    );
    assert_eq!(archive.data_chunks(), 2);
    assert_eq!(stored_data(&archive), data);
    assert_eq!(archive.encoder_delay(), 312);
    assert_eq!(archive.audio_samples(), 1390 * 640 + 312);
    let (estimate, actual) = (estimated_size(&bench.path("disc.cue"), DEFAULT_AUDIO_BITRATE).unwrap(), fs::metadata(&path).unwrap().len());
    assert!((actual * 9 / 10..actual * 5 / 2).contains(&estimate), "{estimate} for {actual}");
    let silent: Vec<usize> = (0..archive.audio_chunks()).filter(|&n| is_silent(&archive.audio_chunk(n).unwrap())).collect();
    // Seconds holding only data are silent, apart from the one that still
    // carries the delayed end of the first track.
    assert!([4, 5, 6, 7, 13, 14, 17].iter().all(|n| silent.contains(n)), "{silent:?}");
    assert!([0, 1, 8, 9, 10, 11, 15, 16].iter().all(|n| !silent.contains(n)), "{silent:?}");

    let disc = &extract_pecd(ExtractOptions { input: &path, out_dir: &bench.path("out"), write_empty: true, dump: false, progress: None }).unwrap()[0];
    let bin = fs::read(&disc.bin).unwrap();
    assert_eq!(bin.len(), 1390 * RAW);
    for (start, original) in [(0, &music[0]), (655, &music[1]), (845, &music[2])] {
        let decoded = &bin[start * RAW..start * RAW + original.len()];
        assert!(distortion(original, decoded) < 0.01, "track at {start}: {}", distortion(original, decoded));
    }
    // No click where one-second chunks meet: 10 ms around each boundary.
    for boundary in [44_100 * 4usize, 44_100 * 4 * 10, 44_100 * 4 * 11] {
        let (from, to) = (boundary - 1764, boundary + 1764);
        let source = [quiet(0), music[0].clone(), quiet(505), music[1].clone(), music[2].clone(), quiet(170)].concat();
        assert!(distortion(&source[from..to], &bin[from..to]) < 0.02);
    }
}

#[test]
fn bios_images_come_back_and_nothing_readable_is_stored() {
    let bench = Bench::new();
    let (path, _, _) = typical_disc(&bench);
    let bios = read_bios(fs::File::open(&path).unwrap()).unwrap();
    assert_eq!(bios.bios.unwrap(), vec![0x12; 262_144]);
    assert_eq!(bios.bios2.unwrap(), vec![0x34; 262_144]);
    let bytes = fs::read(&path).unwrap();
    assert!(!bytes.windows(64).any(|w| w.iter().all(|b| *b == 0x12) || w.iter().all(|b| *b == 0x34)));
    assert_eq!(&bytes[..23], b"\0\0\0\0PECDarch\x07\0\0\0tg16cd\0");
}

#[test]
fn every_supported_track_source_gives_the_same_disc() {
    let bench = Bench::new();
    let (data, music) = (user_data(33, 5), tone(100, 880.0));
    let opening = tone(150, 440.0);
    let expected = [track(true, 0, 0, 150), track(false, 225, 375, 33), track(true, 150, 558, 100)];
    let mut wave = b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0\x02\0".to_vec();
    wave.extend(44_100u32.to_le_bytes());
    wave.extend(176_400u32.to_le_bytes());
    wave.extend(b"\x04\0\x10\0LIST\x03\0\0\0abc\0data");
    wave.extend((music.len() as u32).to_le_bytes());
    wave.extend(&music);
    let swapped: Vec<u8> = music.chunks_exact(2).flat_map(|b| [b[1], b[0]]).collect();
    let layouts: [(&str, Vec<(&str, Vec<u8>)>); 4] = [
        ("FILE \"all.bin\" BINARY\nTRACK 01 AUDIO\nINDEX 01 00:00:00\nTRACK 02 MODE1/2352\nPREGAP 00:03:00\nINDEX 01 00:02:00\nTRACK 03 AUDIO\nPREGAP 00:02:00\nINDEX 01 00:02:33\n",
         vec![("all.bin", [opening.clone(), raw_sectors(&data), music.clone()].concat())]),
        // One BIN mixing 2048-byte and 2352-byte sectors.
        ("FILE \"mixed.bin\" BINARY\nTRACK 01 AUDIO\nINDEX 01 00:00:00\nTRACK 02 MODE1/2048\nPREGAP 00:03:00\nINDEX 01 00:02:00\nTRACK 03 AUDIO\nPREGAP 00:02:00\nINDEX 01 00:02:33\n",
         vec![("mixed.bin", [opening.clone(), data.clone(), music.clone()].concat())]),
        ("FILE \"1.bin\" BINARY\nTRACK 01 AUDIO\nINDEX 01 00:00:00\nFILE \"2.iso\" BINARY\nTRACK 02 MODE1/2048\nPREGAP 00:03:00\nINDEX 01 00:00:00\nFILE \"3.wav\" WAVE\nTRACK 03 AUDIO\nPREGAP 00:02:00\nINDEX 01 00:00:00\n",
         vec![("1.bin", opening.clone()), ("2.iso", data.clone()), ("3.wav", wave)]),
        ("FILE \"1.bin\" BINARY\nTRACK 01 AUDIO\nINDEX 01 00:00:00\nFILE \"2.iso\" BINARY\nTRACK 02 MODE1/2048\nPREGAP 00:03:00\nINDEX 01 00:00:00\nFILE \"3.bin\" MOTOROLA\nTRACK 03 AUDIO\nPREGAP 00:02:00\nINDEX 01 00:00:00\n",
         vec![("1.bin", opening.clone()), ("2.iso", data.clone()), ("3.bin", swapped)]),
    ];
    let mut reference: Option<Vec<u8>> = None;
    for (cue, files) in &layouts {
        let path = bench.convert(cue, files).unwrap();
        let archive = PcdArchive::open(&path).unwrap();
        assert_eq!(archive.info()[0].tracks, expected, "{cue}");
        assert_eq!(stored_data(&archive), data, "{cue}");
        let bytes = fs::read(&path).unwrap();
        // Same content from any source must give the same archive, every time.
        assert!(reference.get_or_insert_with(|| bytes.clone()) == &bytes, "{cue}");
    }
}

#[test]
fn damaged_inputs_are_reported() {
    let bench = Bench::new();
    let sheet = |mode: &str| format!("FILE \"d.bin\" BINARY\nTRACK 01 {mode}\nINDEX 01 00:00:00\n");
    let error = |cue: &str, bytes: Vec<u8>| format!("{:#}", bench.convert(cue, &[("d.bin", bytes)]).unwrap_err());
    assert!(error(&sheet("MODE1/2352"), vec![1; 31]).contains("whole number"));
    assert!(error(&sheet("AUDIO"), vec![]).contains("shorter"));
    assert!(error("FILE \"gone.bin\" BINARY\nTRACK 01 AUDIO\nINDEX 01 00:00:00\n", vec![]).contains("gone.bin"));
    let (path, _, _) = typical_disc(&bench);
    let bytes = fs::read(&path).unwrap();
    for keep in [0, 7, 300_000, bytes.len() - 1] {
        fs::write(bench.path("cut.pcd"), &bytes[..keep]).unwrap();
        assert!(PcdArchive::open(bench.path("cut.pcd")).is_err(), "{keep}");
    }
    fs::write(bench.path("super.bin"), b"short").unwrap();
    assert!(error(&sheet("AUDIO"), tone(10, 440.0)).contains("256 KiB"));
    assert!(PcdArchive::open(Path::new("missing.pcd")).is_err());
}
