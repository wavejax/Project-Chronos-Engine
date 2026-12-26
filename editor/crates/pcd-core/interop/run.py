#!/usr/bin/env python3
"""Check that pcd-core and the older pecd converter understand each other.

Usage: run.py PCD_EXAMPLE_PROGRAM PECD_DIRECTORY
Only generated tones and counting patterns are used.
"""
import math
import pathlib
import shutil
import struct
import subprocess
import sys
import tempfile

RAW = 2352


def tone(sectors, frequency):
    count = sectors * 588
    wave = (0.4 * 32767 * math.sin(2 * math.pi * frequency * n / 44100) for n in range(count))
    return b"".join(struct.pack("<hh", int(s), int(s * 0.7)) for s in wave)


def data(sectors, seed):
    user = [bytes((i * 7 + s * 13 + seed) % 251 for i in range(2048)) for s in range(sectors)]
    return b"".join(user), b"".join(bytes(16) + sector + bytes(288) for sector in user)


def main():
    program, pecd = sys.argv[1], pathlib.Path(sys.argv[2]).resolve()
    here = pathlib.Path(__file__).resolve().parent
    with tempfile.TemporaryDirectory() as name:
        work = pathlib.Path(name)
        first, raw_first = data(300, 9)
        last, raw_last = data(20, 77)
        music = [tone(150, 440), tone(190, 330), tone(40, 700) + bytes(300 * RAW) + tone(35, 500)]
        disc = music[0] + bytes(225 * RAW) + raw_first + bytes(150 * RAW) + music[1] + music[2] + bytes(150 * RAW) + raw_last
        (work / "disc.bin").write_bytes(disc)
        (work / "disc.cue").write_text(
            'FILE "disc.bin" BINARY\n  TRACK 01 AUDIO\n    INDEX 01 00:00:00\n'
            "  TRACK 02 MODE1/2352\n    INDEX 00 00:02:00\n    INDEX 01 00:05:00\n"
            "  TRACK 03 AUDIO\n    INDEX 00 00:09:00\n    INDEX 01 00:11:00\n"
            "  TRACK 04 AUDIO\n    INDEX 01 00:13:40\n"
            "  TRACK 05 MODE1/2352\n    INDEX 00 00:18:40\n    INDEX 01 00:20:40\n")
        cards = [work / "super.bin", work / "system.bin"]
        for seed, card in enumerate(cards):
            card.write_bytes(bytes((i * 31 + seed * 7) % 253 for i in range(262144)))
        mine, theirs = work / "mine.pcd", work / "theirs.pcd"
        subprocess.run([program, "create", work / "disc.cue", mine, *cards], check=True)
        subprocess.run(["dotnet", "run", "--project", here, "-c", "Release", f"-p:PecdDir={pecd}", "--",
                        work / "disc.cue", mine, theirs, *cards], check=True)
        # The same disc as a CHD image, from the real chdman, must give the
        # same archive byte for byte. The second disc declares its pregaps in
        # the sheet instead of storing them.
        (work / "a.bin").write_bytes(music[0])
        (work / "b.iso").write_bytes(first)
        (work / "c.bin").write_bytes(music[1])
        (work / "split.cue").write_text(
            'FILE "a.bin" BINARY\n  TRACK 01 AUDIO\n    INDEX 01 00:00:00\n'
            'FILE "b.iso" BINARY\n  TRACK 02 MODE1/2048\n    PREGAP 00:03:00\n    INDEX 01 00:00:00\n'
            'FILE "c.bin" BINARY\n  TRACK 03 AUDIO\n    PREGAP 00:02:00\n    INDEX 01 00:00:00\n')
        for disc_name in ("disc", "split") if shutil.which("chdman") else ():
            subprocess.run(["chdman", "createcd", "-i", work / f"{disc_name}.cue", "-o", work / f"{disc_name}.chd"],
                           check=True, stdout=subprocess.DEVNULL)
            for kind in ("cue", "chd"):
                subprocess.run([program, "create", work / f"{disc_name}.{kind}", work / f"{disc_name}-{kind}.pcd", *cards],
                               check=True, stderr=subprocess.DEVNULL)
            same = (work / f"{disc_name}-cue.pcd").read_bytes() == (work / f"{disc_name}-chd.pcd").read_bytes()
            assert same, f"{disc_name}: the CHD image gives a different archive"
            print(f"same      archive from {disc_name}.cue and {disc_name}.chd")
        # And the other way round: read the older converter's archive here.
        subprocess.run([program, "extract", theirs, work / "back"], check=True)
        back = (work / "back" / "theirs.bin").read_bytes()
        assert len(back) == len(disc), "the extracted disc has a different length"
        for start, sectors, user in ((375, 300, first), (1540, 20, last)):
            found = b"".join(back[(start + s) * RAW + 16:(start + s) * RAW + 16 + 2048] for s in range(sectors))
            assert found == user, f"data at sector {start} differs"
        for start, original in ((0, music[0]), (825, music[1]), (1015, music[2])):
            a = struct.unpack(f"<{len(original) // 2}h", original)
            b = struct.unpack(f"<{len(original) // 2}h", back[start * RAW:start * RAW + len(original)])
            distortion = sum((x - y) ** 2 for x, y in zip(a, b)) / sum(x * x for x in a)
            assert distortion < 0.02, f"music at sector {start} differs ({distortion:.4f})"
        print("pcd-core read the older converter's archive correctly")


if __name__ == "__main__":
    main()
