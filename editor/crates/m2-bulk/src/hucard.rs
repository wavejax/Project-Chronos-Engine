//! Cleaning up HuCard dumps so the console's emulator accepts them.
use anyhow::{ensure, Result};

const BANK: usize = 8 * 1024;
const COPIER_HEADER: usize = 512;
/// The largest cards were 20 Mbit; leave room for modern homebrew.
const LARGEST: usize = 4 * 1024 * 1024;

#[derive(Debug, PartialEq, Eq)]
pub struct HuCard {
    pub rom: Vec<u8>,
    pub changes: Vec<&'static str>,
}

/// The CPU starts at the address in the last two bytes of the first bank, which
/// has to point into that bank as mapped at power-on (0xe000 and up).
fn starts_correctly(high_byte: u8) -> bool {
    high_byte >= 0xe0
}

pub fn clean(mut rom: Vec<u8>) -> Result<HuCard> {
    ensure!(rom.len() >= BANK, "too small to be a HuCard ({} bytes)", rom.len());
    ensure!(rom.len() <= LARGEST + COPIER_HEADER, "too large to be a HuCard");
    let mut changes = Vec::new();
    if rom.len() % BANK == COPIER_HEADER {
        rom.drain(..COPIER_HEADER);
        changes.push("removed a 512-byte copier header");
    }
    // Some old dumps of American cards have the bits of every byte reversed,
    // because the TurboGrafx-16 wires its card slot the other way round.
    let start = rom[BANK - 1];
    if !starts_correctly(start) && starts_correctly(start.reverse_bits()) {
        rom.iter_mut().for_each(|byte| *byte = byte.reverse_bits());
        changes.push("corrected reversed bits from an American card");
    }
    Ok(HuCard { rom, changes })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card() -> Vec<u8> {
        let mut rom: Vec<u8> = (0..4 * BANK).map(|i| (i % 253) as u8).collect();
        rom[BANK - 1] = 0xe1;
        rom
    }

    #[test]
    fn good_dumps_are_untouched() {
        assert_eq!(clean(card()).unwrap(), HuCard { rom: card(), changes: vec![] });
    }

    #[test]
    fn headers_and_reversed_bits_are_corrected_together() {
        let mut dump = vec![0x55; COPIER_HEADER];
        dump.extend(card().iter().map(|byte| byte.reverse_bits()));
        let cleaned = clean(dump).unwrap();
        assert_eq!(cleaned.rom, card());
        assert_eq!(cleaned.changes.len(), 2);
    }

    #[test]
    fn unrecognisable_start_addresses_are_left_alone() {
        let mut rom = card();
        rom[BANK - 1] = 0x18; // Also outside the bank when reversed.
        assert_eq!(clean(rom.clone()).unwrap().rom, rom);
        assert!(clean(vec![0; 100]).is_err());
        assert!(clean(vec![0; 8 * 1024 * 1024]).is_err());
    }
}
