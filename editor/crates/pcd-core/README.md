# pcd-core

Reads and writes `.pcd`, the CD image format the PC Engine Mini / CoreGrafx Mini /
TurboGrafx-16 Mini engine loads. It converts a CUE sheet and its tracks, or a CHD
image, into one archive and reads the two System Card images back out of an existing archive.

## Where this implementation comes from

The upstream editor links a private converter, so outside contributors cannot
build it. This crate is an independent replacement with the same small interface.
It contains no code from that converter or from the older `pecd` tool. The layout
below was worked out by converting synthetic discs (generated tones and counting
patterns) and studying the resulting bytes. No game, BIOS or console data was used.

`tests/roundtrip.rs` covers this crate on its own. The `Interoperability` job in
CI also converts synthetic discs with both this crate and the public `pecd` tool,
then has each one read the other's output. It checks CHD images made by the
real `chdman` as well: they must give the same archive as the CUE sheet.

## Layout

All integers are little endian.

| Offset | Content |
|---|---|
| 0 | `u32` zero, then the ASCII tag `PECD` |
| 8 | Sections: 4-byte tag, `u32` length, payload. A tag of four zero bytes ends the list |
| after the sections | Data chunks, then audio chunks |

| Section | Payload |
|---|---|
| `arch` | `tg16cd` and a terminating zero, never scrambled |
| `info` | Track count, then per track: pregap sectors (bit 31 set for audio), first sector, length. A scrambled archive appends its `u32` key in clear |
| `offs` | Data sector count, sectors per data chunk (128), data chunk count, audio chunk count, then the file offset of every chunk plus the end of the file |
| `audz` | Total 48 kHz samples including encoder delay, the encoder delay, then one second of encoded silence |
| `bio2`, `bios` | 256 KiB System Card and Super System Card images |

**Data chunks** hold up to 128 user-data sectors of 2048 bytes as one LZ4 block.
Only sectors from each data track's index 01 onward are stored, back to back.

**Audio chunks** cover one second (75 sectors) of the *whole* disc timeline, with
silence where the disc holds data. Each has a packet count and packet lengths as
7-bit variable-length integers, then 20 ms stereo Opus packets. A silent second
has a zero-length chunk and is played from `audz`.

**Scrambling** XORs a section or chunk with a multiply-with-carry keystream seeded
from the archive key and an item key: the stored section length, `0x10000 + index`
for data chunks, or `0x20000 + index` for audio chunks. See `src/cipher.rs`.
