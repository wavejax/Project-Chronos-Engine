# Importing a whole collection

`chronos-bulk` puts a folder of games on a USB drive for the PC Engine Mini,
CoreGrafx Mini or TurboGrafx-16 Mini. It works out titles, folders, covers and
settings, lets you change any of them in a spreadsheet, and then builds the
library. Run it again whenever your collection changes: the library is updated in
place and save data stays with its game.

You supply the games and a backup of your own console. Neither is included.

## Before the first import

1. **Console firmware.** The console needs the Chronos 1.0 or newer startup files
   on partitions 6 and 7. The older Project Chronos hack is not enough: it does
   not know where this library keeps its games. See
   [updating from the older hack](#updating-from-the-older-hack).
2. **Console backup.** The `BACKUP` folder made by `setup.bat`, or another
   source the editor accepts for a new library. The menu, the original fonts and
   the System Card files for CD games come from it.
3. **USB drive.** It must be formatted as FAT32, with an MBR partition table. The
   console uses the first partition it finds, so make only one. Windows 10 does not
   offer FAT32 for drives over 32 GB. [Rufus](https://rufus.ie) does: choose **Non
   bootable**, the partition scheme MBR and the file system **Large FAT32**.
   Formatting erases the drive. The program warns about unsuitable drives.

Cards take very little room. For CDs, count on the size of the data tracks,
slightly compressed, plus 86 MB per hour of music.

### Updating from the older hack

If you installed Project Chronos with `setup.bat`:

1. Find the `BACKUP` folder from that time and copy it somewhere safe. It should
   contain `mmcblk0p6`, `mmcblk0p7` and `mmcblk0p9`. **Do not make the backup
   again if you have it:** the new files would replace the original partitions 6
   and 7 with the hacked ones.
2. Connect the console as you did then, start `setup.bat` and choose **2 - Enter
   recovery mode**. Only if you have no backup, also choose **3 - Backup nand and
   partitions**. The games in it are the original ones either way.
3. Download `chronos-p6.zip` and `chronos-p7.zip` from the upstream project's
   [1.0 alpha release](https://github.com/Zorglub51/Project-Chronos-Engine/releases/tag/v1.0.0-alpha).
   Do not unpack them.
4. Close `setup.bat`, start the editor, open **Console backups and partitions…**
   and choose **Check connection**. Restore `chronos-p6.zip` to P6 and then
   `chronos-p7.zip` to P7. Check the target each time, and wait until the
   verification has finished. Leave all other partitions alone.

Without a USB drive the console then starts as it did from the factory. Drives made
for the older hack no longer work. To go back, enter recovery mode again and choose
**5** and **7** in `setup.bat`, which restore partitions 6 and 7 from the `BACKUP`
folder beside it.

These startup files are an alpha version, copied from the author's own Japanese PC
Engine Mini. Their USB scripts are the same as those in
[console-mod](../console-mod/README.md), which this library is made for. At their
release they had not been installed on a second console, and other models have not
been tried. Recovery mode is built into the console's chip and
does not depend on them, so the backup can be put back. See
[console partitions](../editor/docs/console-partitions.md).

## Arrange your games

Folders on your computer become folders on the console:

```text
My games/
  1. Favourites/                      numbers only set the order
    Bonk's Adventure (USA).pce
    Bonk's Adventure (USA).png        cover: same name as the game
  2. Shooters/
    folder.png                        optional picture for the folder
    Blazing Lazers (USA).pce
    Gate of Thunder (USA)/            a CD game in its own folder
      Gate of Thunder (USA).cue
      Gate of Thunder (USA) (Track 01).bin
      ...
      cover.png
  TurboGrafx-16/                      this name selects the console's other menu
    Classics/
      Dungeon Explorer (USA).zip
```

- **Cards:** `.pce`, `.sgx`, packed `.pce.m`, or a ZIP file with one card in it.
  Copier headers and reversed American dumps are corrected on the way in; your
  own files are never changed.
- **CDs:** `.cue` with its `.bin`, `.iso` or `.wav` tracks, `.chd`, or `.pcd`.
  Extract 7z and RAR archives first.
- **Titles** are the file names without the notes in brackets. `(USA)`,
  `(Japan)`, `[T-En by ...]` and similar notes are used but not shown. A leading
  article is put back, so "Legendary Axe, The" becomes "The Legendary Axe".
- **Covers** can also stay in a separate folder, named after the games, such as
  a downloaded box art collection. The libretro collections for
  [cards](https://github.com/libretro-thumbnails/NEC_-_PC_Engine_-_TurboGrafx_16) and
  [CDs](https://github.com/libretro-thumbnails/NEC_-_PC_Engine_CD_-_TurboGrafx-CD) have a
  picture for about nine in ten games; use their `Named_Boxarts` folders. Odd
  shapes are shown whole on a matching background. Games without a cover get a
  card with their title.
- **Folders inside folders** are joined, as in "CD - Shooters", because the
  console has only one level.
- Games left outside any folder are grouped by type if there are more than 20.

### The console's limits

A menu shows at most 50 entries, and a folder at most 49 games. Larger folders
are split by letter, for example "Shooters A-F" and "Shooters G-Z". There are two
menus, PC Engine and TurboGrafx-16, so a full library has plenty of room.

## Choosing between versions

If the collection has several versions of a game, the program can keep only the
best. It knows that *Gunhed* is *Blazing Lazers* and that a card and a CD version
are different games. The usual order is:

1. official English releases, including Japanese releases that are in English;
2. English fan translations;
3. Japanese releases.

`--prefer translated,english,japanese` puts fan translations first. A release that
is known not to work gives way to one that does. Otherwise final releases beat
prototypes, newer revisions beat older ones and verified dumps beat bad ones.
Versions that are not used stay in the plan, switched off, so you can choose
differently for any game.

A translation is recognised from `[T-En ...]`, `[T+Eng ...]`, `[tr en]`,
"English" or "Translated" in the file name, or a folder named "Translations".
Well-known English titles count as the same game as the original: *Rondo of Blood*
and *Akumajou Dracula X*, for example. For titles it does not know, the program
keeps both and you can switch one off in the plan.

## Guided import

Start `chronos-bulk.exe`, or drop your games folder on it, and answer the
questions. It pauses after writing the plan so you can edit it.

## The plan

`chronos-plan.csv` has one row per game and opens in any spreadsheet.

| Column | Meaning |
|---|---|
| Include | `yes` or `no` |
| Menu | `PC Engine` or `TurboGrafx-16` |
| Folder | Menu folder; empty for the main menu. `Shooters; Favourites` puts a game in both, each with its own saves |
| Order | Optional position in the folder, for both the date and name views. Games without one follow |
| Title, Japanese title | Shown when the console is set to English or Japanese |
| Type | `HuCard`, `SuperGrafx`, `CD-ROM2`, `Super CD-ROM2` or `Arcade CD-ROM2` |
| Players | Shown on the game's card |
| Genre, Released | Used for sorting. The console starts with release date; its sort icon switches to name and genre |
| Region | `us` or `jp`: the machine the game believes it runs on |
| Case | `black`, `white`, `wide` or `SuperGrafx` |
| Cover | Picture file; empty for a title card |
| Notes | Why a game is switched off, corrections made, known faults |
| File | Which file the row is about. Leave it as it is |

Save it as CSV, in place, and close the spreadsheet before building. It may show
dates in its own way, such as "Apr-90"; the program understands those too.

After adding games, make the plan again: new games get rows and your changes are
kept. `--fresh` starts over instead. The last column, Suggested, records what the
program proposed so that it can tell your choices from its own.

### Games known not to work

About two dozen games do not run properly in the console's emulator. They are
switched off with a note. The information comes from community testing with
earlier versions, so it is worth trying one you care about.

## Commands

```text
chronos-bulk plan "D:\My games" --covers "D:\Box art" --best-version
chronos-bulk build "D:\My games\chronos-plan.csv" --usb F: --backup "D:\Chronos\BACKUP" --built-in-games
chronos-bulk build "D:\My games\chronos-plan.csv" --usb F:
chronos-bulk check F:
```

- `--built-in-games` puts the games that came with the console in one folder.
- `--remove-missing` takes out games that are no longer in the plan. Any save data
  is moved to `library/removed` first. If a file in the plan cannot be read, for
  example because its drive is not connected, nothing is taken out that time.
- `--max-per-folder 25` makes smaller folders.
- `--audio-kbps 128` makes CD games smaller. The default of 192 matches the
  existing converter.

## What a later run does

Games are recognised by their contents, not their names. Renaming a file or
moving it to another folder moves its entry, together with its saves. Discs
already converted are not converted again, and an interrupted run continues where
it stopped. Covers, banners and other settings changed in the editor are kept, and
games added in the editor are left alone.

Converting a CD with 20 minutes of music takes about half a minute on an older
laptop, and several are converted at once, so a few hundred CDs need a few hours.
If the drive fills up, the games that fit are added and the others are listed at
the end.

## How it is tested

Continuous integration builds a library of every game in the bundled table from
synthetic files and opens all of its menus with the reader that runs on the
console (`console-mod/hook-src/catalog_library.h`). It does not measure speed or
memory use on a real console. The upstream project has tested menus of up to 22
entries on hardware, so start with a few folders before filling a drive.
