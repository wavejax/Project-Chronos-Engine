//! Command-line access for interoperability checks.
use anyhow::{bail, Result};
use pcd_core::{create_pecd, extract_pecd, CreateOptions, ExtractOptions};
use std::path::{Path, PathBuf};

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let progress = |message: &str| eprintln!("{message}");
    match args[..] {
        ["create", cue, out, super_bios, syscard] => create_pecd(CreateOptions {
            cue_paths: &[PathBuf::from(cue)],
            out_path: Path::new(out),
            super_bios: Path::new(super_bios),
            syscard: Path::new(syscard),
            arch_key: 0x4348_524f,
            lz_level: Default::default(),
            progress: Some(&progress),
        }),
        ["extract", input, out_dir] => extract_pecd(ExtractOptions {
            input: Path::new(input),
            out_dir: Path::new(out_dir),
            write_empty: true,
            dump: false,
            progress: Some(&progress),
        })
        .map(|_| ()),
        _ => bail!("Usage: pcd create DISC.CUE OUT.PCD SUPER_CARD SYSTEM_CARD\n       pcd extract IN.PCD OUT_DIR"),
    }
}
