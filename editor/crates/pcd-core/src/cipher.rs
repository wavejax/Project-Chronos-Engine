//! Keystream that scrambles PCD sections and chunks. XOR makes the same call
//! scramble and unscramble.
//!
//! The generator is a multiply-with-carry sequence with a second lagged term,
//! established from recorded input/output pairs. The wrap test is deliberately
//! `0xffff_fffe`, one lower than the textbook form: pairs constructed to land on
//! that boundary show it. Random samples almost never reach it, but the bytes in
//! a full game collection would.

const MULTIPLIER: i64 = 177;

pub(crate) fn data_chunk_key(index: usize) -> u32 {
    0x1_0000 + index as u32
}

pub(crate) fn audio_chunk_key(index: usize) -> u32 {
    0x2_0000 + index as u32
}

/// An archive key of zero means the archive is not scrambled.
pub(crate) fn apply(bytes: &mut [u8], archive_key: u32, item_key: u32) {
    if archive_key == 0 {
        return;
    }
    let mut older = i64::from(item_key) + 1;
    let mut last = i64::from(archive_key);
    let mut carry = 0i64;
    for word in bytes.chunks_mut(4) {
        let product = MULTIPLIER * last + carry - older;
        carry = product >> 32;
        let mut sum = (product & 0xffff_ffff) + carry;
        if sum >= 0xffff_fffe {
            sum += 1;
            carry += 1;
        }
        let next = sum as u32;
        older = last;
        last = i64::from(next);
        for (byte, key) in word.iter_mut().zip(next.to_le_bytes()) {
            *byte ^= key;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stream(archive: u32, item: u32, length: usize) -> String {
        let mut bytes = vec![0; length];
        apply(&mut bytes, archive, item);
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    #[test]
    fn matches_recorded_streams_including_the_wrap_boundary() {
        for (archive, item, expected) in VECTORS {
            assert_eq!(&stream(*archive, *item, 16), expected, "{archive:08x}/{item:08x}");
        }
    }

    #[test]
    fn is_its_own_inverse_and_handles_partial_words() {
        let original: Vec<u8> = (0..=255).cycle().take(1023).collect();
        let mut bytes = original.clone();
        apply(&mut bytes, 0x4348_524f, data_chunk_key(3));
        assert_ne!(bytes, original);
        apply(&mut bytes, 0x4348_524f, data_chunk_key(3));
        assert_eq!(bytes, original);
        assert_eq!(stream(0x4348_524f, 1, 5), stream(0x4348_524f, 1, 8)[..10]);
        assert_eq!(stream(0, 7, 8), "0000000000000000");
    }

    // Recorded pairs. The last group lands on, just before and just after 2^32-1.
    const VECTORS: &[(u32, u32, &str)] = &[
        (0x4348_524f, 0, "cce8008546a358b26ffb47ca7e356c29"),
        (0x4348_524f, 0x1234_5678, "5492cc7242da281cb05572058464e4a7"),
        (0x0000_0001, 0x8000_0000, "af00008055790080c6e35300e80200ba"),
        (0xffff_ffff, 0x0000_0000, "ffffffffb1000000117b00000f165500"),
        (0xc123_4567, 0x8962_fcbc, "ffffffff1dbbdc3ee85f9d76c694f2c3"),
        (0x8000_0001, 0x8000_0109, "ffffffff560000807e3c008077d32900"),
        (0x8000_0001, 0x8000_0108, "0000000056000080cd3b008017592900"),
        (0x8000_0001, 0x8000_0107, "01000000070100802db60080c6f47d00"),
        (0x8000_0001, 0x8000_0106, "02000000b80100808d3001807590d200"),
    ];
}
