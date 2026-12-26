//! A prepared library and a games folder made only of synthetic data.
#![allow(dead_code)]
pub mod console;

use indexmap::IndexMap;
use m2_bulk::{apply, facts::Facts, plan, scan, Event};
use m2_psb::{Stream, Value};
use std::{
    fs,
    path::{Path, PathBuf},
};

fn object(fields: Vec<(&str, Value)>) -> Value {
    Value::Object(fields.into_iter().map(|(name, value)| (name.to_owned(), value)).collect::<IndexMap<_, _>>())
}

/// The smallest font the engine's font format allows.
fn font() -> Vec<u8> {
    let number = Value::Int;
    let glyph = object(
        [("a", -2), ("b", 26), ("d", 30), ("h", 2), ("height", 32), ("id", 0), ("w", 2), ("width", 2), ("x", 0), ("y", 0)]
            .map(|(name, value)| (name, number(value)))
            .to_vec(),
    );
    let texture = object(vec![
        ("type", Value::String("A8".into())),
        ("width", number(2)),
        ("height", number(2)),
        ("pixel", Value::Stream(Stream { index: 0, data: vec![10, 20, 30, 40] })),
    ]);
    let font = object(vec![
        ("code", object(vec![("あ", glyph)])),
        ("source", Value::Array(vec![texture])),
        ("minHeight", number(32)),
        ("maxHeight", number(32)),
        ("version", Value::Float(1.08)),
    ]);
    m2_psb::write(&font, 4).unwrap()
}

pub struct Bench {
    pub dir: tempfile::TempDir,
}

impl Bench {
    /// `usb` and `games` are empty.
    pub fn blank() -> Self {
        let bench = Self { dir: tempfile::Builder::new().prefix("chronos é ").tempdir().unwrap() };
        fs::create_dir(bench.usb()).unwrap();
        fs::create_dir(bench.games()).unwrap();
        bench
    }
    /// `usb` holds a library as the editor leaves it after creation, without
    /// any of the console's own files; `games` is empty.
    pub fn new() -> Self {
        let bench = Self::blank();
        for folder in ["library/published/roms", "library/published/save", "library/templates/system/font", "library/runtime/back", "game/system/font"] {
            fs::create_dir_all(bench.usb().join(folder)).unwrap();
        }
        for lineup in ["jp", "us"] {
            fs::create_dir_all(bench.library().join(lineup)).unwrap();
            fs::write(bench.library().join(lineup).join("gamelist.json"), "[]\n").unwrap();
        }
        for name in ["makoto_basefont.psb.m", "makoto_basefont_18pt.psb.m", "makoto_basefont_32pt.psb.m"] {
            fs::write(bench.library().join("templates/system/font").join(name), m2_mzs::pack_default(&font(), name).unwrap()).unwrap();
        }
        m2_publish::runtime_assets::prepare_entry_assets(&bench.library().join("runtime/back")).unwrap();
        fs::write(bench.library().join(".chronos-library-v2"), "2\n").unwrap();
        bench
    }
    pub fn usb(&self) -> PathBuf {
        self.dir.path().join("usb")
    }
    pub fn library(&self) -> PathBuf {
        self.usb().join("library")
    }
    pub fn games(&self) -> PathBuf {
        self.dir.path().join("My games")
    }

    pub fn put(&self, name: &str, bytes: &[u8]) {
        let path = self.games().join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }
    pub fn card(&self, name: &str, seed: u32) {
        self.put(name, &card(seed));
    }
    pub fn picture(&self, name: &str, colour: [u8; 3]) {
        let path = self.games().join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        image::RgbImage::from_pixel(64, 64, image::Rgb(colour)).save(path).unwrap();
    }
    /// A disc with one second of sound and a little data. `name` has no extension.
    pub fn disc(&self, name: &str, seed: u32) {
        let file = Path::new(name).file_name().unwrap().to_string_lossy().into_owned();
        let sound: Vec<u8> = (0..75 * 588u32)
            .flat_map(|n| {
                let phase = f64::from(n) * f64::from(300 + seed % 200) * std::f64::consts::TAU / 44_100.0;
                let sample = ((phase.sin() * 9_000.0) as i16).to_le_bytes();
                [sample, sample].concat()
            })
            .collect();
        self.put(&format!("{name} (Track 1).bin"), &sound);
        self.put(&format!("{name} (Track 2).iso"), &(0..2048 * 9).map(|n: u32| (n.wrapping_mul(seed * 2 + 1) >> 5) as u8).collect::<Vec<_>>());
        self.put(
            &format!("{name}.cue"),
            format!("FILE \"{file} (Track 1).bin\" BINARY\n TRACK 01 AUDIO\n  INDEX 01 00:00:00\nFILE \"{file} (Track 2).iso\" BINARY\n TRACK 02 MODE1/2048\n  PREGAP 00:03:00\n  INDEX 01 00:00:00\n").as_bytes(),
        );
    }
    /// An archive in the store, as the console's own CD games would leave.
    pub fn console_disc(&self) {
        self.archive_with_system_cards(&self.library().join("published/roms/CONSOLE.pcd"));
    }
    fn archive_with_system_cards(&self, archive: &Path) {
        let work = self.dir.path().join("console");
        fs::create_dir_all(&work).unwrap();
        fs::write(work.join("super"), vec![0x12; 262_144]).unwrap();
        fs::write(work.join("system"), vec![0x34; 262_144]).unwrap();
        fs::write(work.join("a.iso"), vec![7; 2048 * 4]).unwrap();
        fs::write(work.join("a.cue"), "FILE \"a.iso\" BINARY\nTRACK 01 MODE1/2048\nINDEX 01 00:00:00\n").unwrap();
        pcd_core::create_pecd(pcd_core::CreateOptions {
            cue_paths: &[work.join("a.cue")], out_path: archive,
            super_bios: &work.join("super"), syscard: &work.join("system"), arch_key: 1, lz_level: Default::default(), progress: None,
        })
        .unwrap();
    }

    pub fn draft(&self, settings: &plan::Settings) -> Vec<plan::Row> {
        let found = scan::scan(&self.games(), Facts::bundled()).unwrap();
        plan::draft(&self.games(), &found, Facts::bundled(), settings).unwrap()
    }
    pub fn options(&self) -> apply::Options {
        apply::Options { usb: self.usb(), games: self.games(), limit: 49, remove_missing: false, audio_bitrate: 96_000, bios: None }
    }
    pub fn apply(&self, rows: &[plan::Row]) -> apply::Report {
        self.apply_with(rows, &self.options())
    }
    pub fn apply_with(&self, rows: &[plan::Row], options: &apply::Options) -> apply::Report {
        apply::apply(rows, options, &|_: Event<'_>| {}).unwrap()
    }

    /// Every file in the library with its contents.
    pub fn snapshot(&self) -> Vec<(PathBuf, Vec<u8>)> {
        fn walk(directory: &Path, out: &mut Vec<(PathBuf, Vec<u8>)>) {
            for entry in fs::read_dir(directory).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() { walk(&path, out) } else { out.push((path.clone(), fs::read(path).unwrap())) }
            }
        }
        let mut files = Vec::new();
        walk(&self.usb(), &mut files);
        files.sort();
        files
    }
    /// Menu as the console would list it: folder name, then its titles.
    pub fn menu(&self, lineup: &str) -> Vec<(String, Vec<String>)> {
        let json = |path: PathBuf| serde_json::from_slice::<serde_json::Value>(&fs::read(path).unwrap()).unwrap();
        let root = self.library().join(lineup);
        let titles = |directory: &Path| -> Vec<String> {
            let list = json(directory.join("gamelist.json"));
            let mut items: Vec<_> = list.as_array().unwrap().iter().filter(|item| !item["folder"].as_str().unwrap().starts_with("FOLDER")).collect();
            items.sort_by_key(|item| item["sor_name"].as_u64().unwrap());
            items.iter().map(|item| json(directory.join(item["folder"].as_str().unwrap()).join("game.json"))["display"]["name_eng"].as_str().unwrap().to_owned()).collect()
        };
        let mut menu: Vec<(String, Vec<String>)> = json(root.join("gamelist.json")).as_array().unwrap().iter()
            .filter_map(|item| item["folder"].as_str().filter(|name| name.starts_with("FOLDER")))
            .map(|name| (json(root.join(name).join("folder.json"))["name"].as_str().unwrap().to_owned(), titles(&root.join(name))))
            .collect();
        if !titles(&root).is_empty() {
            menu.push((String::new(), titles(&root)));
        }
        menu
    }
    /// Directory of the game with this title.
    pub fn find(&self, title: &str) -> PathBuf {
        self.snapshot().into_iter()
            .filter(|(path, _)| path.ends_with("game.json") && !path.starts_with(self.library().join("removed")))
            .find(|(_, bytes)| serde_json::from_slice::<serde_json::Value>(bytes).unwrap()["display"]["name_eng"] == title)
            .unwrap_or_else(|| panic!("{title} is not in the library"))
            .0.parent().unwrap().to_owned()
    }
}

pub fn card(seed: u32) -> Vec<u8> {
    let mut rom: Vec<u8> = (0..16 * 1024u32).map(|n| (n.wrapping_mul(seed.wrapping_mul(2) + 1) >> 7) as u8).collect();
    rom[..4].copy_from_slice(&seed.to_le_bytes());
    rom[0x1fff] = 0xe0;
    rom
}

pub fn json(path: PathBuf) -> serde_json::Value {
    serde_json::from_slice(&fs::read(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))).unwrap()
}
