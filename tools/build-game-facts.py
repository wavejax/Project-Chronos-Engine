#!/usr/bin/env python3
"""Build the game table bundled with the bulk importer.

Combines three openly licensed sources (all CC BY-SA 4.0, credited in
editor/crates/m2-bulk/data/README.md):

* Wikipedia, "List of TurboGrafx-16 games": titles, alternate titles, release
  dates and format;
* libretro-database: genres, player counts, and the names and checksums that
  common ROM collections use;
* PROBLEMS below: games the community found not to work on the console,
  summarised from the Project Chronos compatibility lists.

Usage: build-game-facts.py OUTPUT_DIRECTORY [--cache DIRECTORY]
Names that could not be matched are printed so ALIASES can be extended.
"""
import argparse
import csv
import difflib
import pathlib
import re
import unicodedata
import urllib.parse
import urllib.request

WIKIPEDIA_REVISION = "1392663608"
LIBRETRO_REVISION = "75b018f679a938334ef4e3c4981e53ecfa6341fc"

HUCARD = "NEC - PC Engine - TurboGrafx 16"
SUPERGRAFX = "NEC - PC Engine SuperGrafx"
CD = "NEC - PC Engine CD - TurboGrafx-CD"

# libretro genre -> the editor's default genre list.
GENRES = {
    "Shoot'em Up": "Shooter", "Shooter": "Shooter", "Lightgun Shooter": "Shooter",
    "Action": "Action", "Platform": "Action", "Beat'em Up": "Action",
    "Fighting": "Fighter", "Sports": "Sport", "Sports with Animals": "Sport",
    "Puzzle": "Puzzle", "Racing": "Racing", "Role-playing (RPG)": "RPG",
    "Simulation": "Simulation", "Strategy": "Simulation", "Adventure": "Adventure",
    "Board": "ETC.", "Pinball": "ETC.", "Gambling": "ETC.", "Quiz": "ETC.",
}

# (family, title as listed by Wikipedia) -> (status, note).
PROBLEMS = {
    ("hucard", "Battle Royale"): ("fails", "does not start"),
    ("hucard", "Chikudenya Tobe"): ("fails", "stops at the title screen"),
    ("hucard", "Populous"): ("fails", "stops when a game begins"),
    ("hucard", "Jack Nicklaus' Turbo Golf"): ("partial", "US version has graphics faults; the Japanese version works"),
    ("hucard", "Cross Wiber: Cyber Combat Police"): ("minor", "slight shake at the bottom of the screen"),
    ("hucard", "Jackie Chan's Action Kung Fu"): ("minor", "slight wobble at the bottom of the screen"),
    ("hucard", "Pachio-kun: Juban Shobu"): ("minor", "slight shake during the intro"),
    ("hucard", "Power Gate"): ("minor", "two black lines on screen"),
    ("hucard", "Toy Shop Boys"): ("minor", "small black bar moves across the screen"),
    ("cd", "AV Tanjo"): ("fails", "needs the Game Express card"),
    ("cd", "Bishojo Jyanshi Idol Pai"): ("fails", "needs the Game Express card"),
    ("cd", "CD Bishojo Pachinko 4 Sisters"): ("fails", "needs the Game Express card"),
    ("cd", "CD Hanafuda Bishojo Gambler"): ("fails", "needs the Game Express card"),
    ("cd", "CD Mahjong Bishojo Chushinha"): ("fails", "needs the Game Express card"),
    ("cd", "CD Pachisuro Bishojo Gambler"): ("fails", "needs the Game Express card"),
    ("cd", "Hi-Leg Fantasy"): ("fails", "needs the Game Express card"),
    ("cd", "Develo Magazine Vol. 1"): ("fails", "black screen"),
    ("cd", "Kaizo Chojin Shubibinman 3"): ("fails", "freezes during play"),
    ("cd", "Gulliver Boy"): ("fails", "flickers and freezes during the intro"),
    ("cd", "PC Engine Fan: Special CD-ROM Vol. 1"): ("fails", "black screen"),
    ("cd", "Space Invaders: The Original Game"): ("fails", "black screen after the introduction"),
    ("cd", "Yawara! 2"): ("fails", "freezes at the start"),
    ("cd", "Crazy Hospital"): ("partial", "menus cannot be controlled properly"),
    ("cd", "Fire Pro Joshi"): ("partial", "black screen during matches"),
    ("cd", "Garo Densetsu Special"): ("partial", "characters do not respond to the controls"),
    ("cd", "Hataraku Shojo: Tekipaki Working Love"): ("partial", "freezes after the intro"),
    ("cd", "It Came from the Desert"): ("partial", "reported as not fully playable"),
    ("cd", "Juoki"): ("partial", "the first boss never appears"),
    ("cd", "Popful Mail"): ("partial", "reported as not fully playable"),
    ("cd", "Seiya Monogatari"): ("partial", "freezes early in the story"),
    ("cd", "Snatcher CD-ROMantic: Pilot Disk"): ("partial", "black screen after the menu"),
    ("cd", "Jim Power"): ("minor", "picture sits too high, hiding part of the score"),
    ("cd", "Steam-Heart's"): ("minor", "no music or voices during play"),
    ("cd", "Vasteel 2"): ("minor", "videos are black; press RUN to skip them"),
}

# Collection name -> listed title, for pairs that share too little spelling.
ALIASES = {
    "3x3 Eyes - Sanjiyan Henjou": "Sazan Eyes: Sanjiyan Henjō",
    "A.III. - A Ressha de Ikou III": "A-Ressha de Ikō III",
    "Alnam no Kiba - Juuzoku Juuni Shinto Densetsu": "Fang of Alnam",
    "Armed F": "Formation Armed F",
    "Battle Shanghai - Dragon's Eye": "Shanghai III: Dragon's Eye",
    "Bomberman - Panic Bomber": "Panic Bomber",
    "CD Bishoujo Pachinko - Kyuuma Yon Shimai": "CD Bishōjo Pachinko 4 Sisters",
    "CD Hanafuda - Bishoujo Fan Club": "CD Hanafuda Bishōjo Gambler",
    "Cyber City Oedo 808 - Kemono no Alignment": "Cyber City Oedo: Kemono no Alignment",
    "Exile II - Janen no Jishou": "Exile: Wicked Phenomenon",
    "Fantastic Night Dreams - Cotton": "Cotton",
    "Far East of Eden - Tengai Makyou - Fuun Kabuki-den": "Tengai Makyō: Fūun Kabukiden",
    "Far East of Eden - Tengai Makyou - Ziria": "Tengai Makyō: Ziria",
    "Far East of Eden - Tengai Makyou II - Manji Maru": "Tengai Makyō II: Manji Maru",
    "Gate of Thunder + Bonk's Adventure + Bonk's Revenge": "4 in 1 Super CD",
    "Ginga Ojousama Densetsu Yuna": "Galaxy Fraulein Yuna",
    "Ginga Ojousama Densetsu Yuna 2 - Eien no Princess": "Galaxy Fräulein Yuna 2",
    "Ginga Ojousama Densetsu Yuna HuVIDEO CD": "Galaxy Fräulein Yuna HuVIDEO",
    "GS (Ghost Sweeper) Mikami": "Ghost Sweeper Mikami",
    "Gyuwambler Jiko Chuushinha - Gekitou 36 Janshi": "Gambler Jiko Chūshinha: Gekitō Sanjūroku Janshi",
    "Hu PGA Tour - PowerGolf 2 - Golfer": "Power Golf 2",
    "Hyper Dyne - SideArms Special": "Side Arms Special",
    "In Magical Adventure - Fray CD - Xak Gaiden": "Fray CD: Xak Gaiden",
    "J. B. Harold Series #1 - Murder Club": "J.B. Harold Murder Club",
    "Jack Nicklaus' Greatest 18 Holes of Major Championship Golf": "Jack Nicklaus' Turbo Golf",
    "Jack Nicklaus' World Tour Golf - 162 Holes": "Jack Nicklaus' World Golf Tour",
    "Kuusou Kagaku Sekai Gulliver Boy": "Gulliver Boy",
    "Laser Soft Visual Collection Vol. 1 - Cosmic Fantasy Visual-shuu": "Cosmic Fantasy: Visual Collection",
    "Laser Soft Visual Collection Vol. 2 - Valis Visual-shuu": "Valis: Visual Collection",
    "Legend of Xanadu - Kaze no Densetsu Xanadu II": "Legend of Xanadu II, The",
    "Makai Eiyuuden - Shape Shifter": "Shape Shifter",
    "Mashou Denki - La Valeur": "La Valeur",
    "Mugen Senshi Valis - The Legend of a Fantasm Soldier": "Valis: The Fantasm Soldier",
    "Palladion - Auto Crusher Palladium": "Auto Crusher Palladium",
    "Patlabor - Chapter of Griffon": "Digital Comic Patlabor: Chapter of Griffon",
    "PC Engine Fan - Special CD-ROM^2 Vol. 1": "PC Engine Fan: Special CD-ROM Vol. 1",
    "Quest of Jongmaster - Janshin Densetsu": "Janshin Densetsu: Quest of Jongmaster",
    "Quiz Marugoto the World 2 - Time Machine ni Onegai!": "Quiz Marugoto The World: Time Machine ni Onegai!",
    "Rally Championship": "Championship Rally",
    "Sexy Idol Mahjong - Yakyuuken no Uta": "Sexy Idol Mahjong 2: Yakyūken no Uta",
    "Shiawase Usagi II - Toraware Usagi Sailor Z": "Shiawase Usagi 2",
    "Shin Nihon Pro Wrestling - '94 Battlefield in Tokyo Dome": "Battle Field '94 in Tokyo Dome",
    "Soldier Blade - Special Version": "Soldier Blade Special: Caravan Stage",
    "Space Adventure Cobra - Kokuryuuou no Densetsu": "Cobra: Kokuryū-Ō no Densetsu",
    "Space Adventure Cobra II - Densetsu no Otoko": "Cobra II: Densetsu no Otoko",
    "Spriggan Mark 2 - Re Terraform Project": "Spriggan Mk. II",
    "Time Cruise II": "Time Cruise",
    "Todd's Adventures in Slime World": "Slime World",
    "Travel Eple": "Travel Epuru",
    "Ultra Box Soukangou": "Ultra Box Premiere Issue",
    "Wizardry I, II": "Wizardry I & II",
    "Wizardry III, IV": "Wizardry III & IV",
    "Wrestling Universe - Fire Pro Joshi - Dome Choujo Taisen - Zenjo vs. JWP": "Fire Pro Joshi: Shōmu Chōjo Taisen: Zenjo vs. JWP",
    "Xak": "Xak I & II",
    "YaWaRa! 2 - A Fashionable Judo Girl!": "Yawara! 2",
    "YaWaRa! A Fashionable Judo Girl!": "Yawara!",
    "Yokoyama Mitsuteru Shin Sangokushi - Tenka wa Ware ni": "Shin Sangokushi: Tenka wa Waga ni",
    "Ys III": "Ys III: Wanderers from Ys",
    "Chikudenya Toubei - Kubikiri Yakata Yori": "Chikudenya Tōbē",
    "Eternal City - Toshi Tensou Keikaku": "Toshi Tensō Keikaku Eternal City",
    "Godzilla Bakutou Retsuden": "Godzilla",
    "Hanii in the Sky": "Honey in the Sky",
    "Hanii on the Road": "Honey on the Road",
    "Hisou Kihei X-SERD": "Hisō Kihei Kai-Serd",
    "Jim Power in Mutant Planet": "Jim Power",
    "Jinmu Denshou": "Jinmu Denshō Yaksa",
    "Lode Runner - Lost Labyrinth": "Lode Runner: Ushina Wareta Meikyū",
    "Mahjong Gakuen Mild - Touma Soushirou Toujou": "Mahjong Gakuen Mild",
    "Maniac Pro Wres - Asu e no Tatakai": "Maniac Pro Wrestling",
    "Momotarou Densetsu Gaiden - Dai-1-shuu": "Momotaro Densetsu Gaiden Dai Ichi Shu",
    "Monster Pro Wres": "Monster Pro Wrestling",
    "Nazo no Mascarade": "Nazo no Masquerade",
    "Okaasan to Issho - Niko Niko Pun": "Niko Niko Pun",
    "Power League 5": "Power League V",
    "SideArms": "Side Arms Hyper Dyne",
    "Sugoroku, The '92 - Nari Tore - Nariagari Trendy": "Naritore: The Sugoroku '92",
    "Super Real Mahjong PIV Custom": "Super Real Mahjong PIV",
    "Tenseiryuu - Saint Dragon": "Saint Dragon",
    "Terra Cresta II - Mandoler no Gyakushuu": "Terra Cresta II: Mandler's Counterattack",
    "Xevious - Fardraut Densetsu": "Xevious: Fardraut Saga",
    "You-You Jinsei": "Yūyū Jinsei",
    **{f"ROM^2 Karaoke Volume {n}": f"ROM² Karaoke Vol. {n}" for n in range(1, 6)},
    **{f"Ultra Box {n}-gou": f"Ultra Box No. {n}" for n in range(2, 7)},
}
# Names that English versions go by, official elsewhere or fan-made: listed title -> names.
ENGLISH = {
    "Akumajō Dracula X: Chi no Rondo": ["Castlevania: Rondo of Blood", "Dracula X: Rondo of Blood", "Rondo of Blood"],
    "Bishōjo Senshi Sailor Moon Collection": ["Sailor Moon Collection"],
    "Bishōjo Senshi Sailor Moon": ["Sailor Moon"],
    "Chō Jikū Yōsai Macross 2036": ["Macross 2036"],
    "Chō Jikū Yōsai Macross: Eien no Love Song": ["Macross: Eternal Love Song"],
    "Cosmic Fantasy: Bōken Shōnen Yū": ["Cosmic Fantasy", "Cosmic Fantasy 1"],
    "Fushigi no Umi no Nadia": ["Nadia: The Secret of Blue Water"],
    "Garō Densetsu 2": ["Fatal Fury 2"],
    "Garō Densetsu Special": ["Fatal Fury Special"],
    "Ginga Fukei Densetsu Sapphire": ["Sapphire"],
    "Jaseiken Necromancer": ["Necromancer"],
    "Legend of Xanadu II, The": ["Kaze no Densetsu Xanadu II"],
    "Legend of Xanadu, The": ["Kaze no Densetsu Xanadu"],
    "Linda³": ["Linda Cube"],
    "Mirai Shōnen Conan": ["Future Boy Conan"],
    "Ninja Ryūkenden": ["Ninja Gaiden"],
    "Ryūkō no Ken": ["Art of Fighting"],
    "Seirei Senshi Spriggan": ["Spriggan"],
    "Shiryō Sensen": ["War of the Dead"],
    "Snatcher CD-ROMantic": ["Snatcher"],
    "Sotsugyō: Graduation": ["Graduation"],
    "Strider Hiryū": ["Strider"],
    "Tengai Makyō II: Manji Maru": ["Far East of Eden II: Manji Maru"],
    "Tengai Makyō: Fūun Kabukiden": ["Far East of Eden: Kabukiden"],
    "Tengai Makyō: Ziria": ["Far East of Eden: Ziria"],
}
# Similar names that are separate releases.
SEPARATE = ("PC Engine Hyper Catalog", "TV Sports Baseball")
# Released games that the Wikipedia list leaves out: kind, title, Japanese date.
MISSING = [
    ("hucard", "The NewZealand Story", "1990-02-23"),
    ("hucard", "R-Type II", "1988-06-03"),
    ("hucard", "The Tower of Druaga", "1992-06-25"),
    ("cd", "Faerie Dust Story: Meikyuu no Elfeene", "1990-07-06"),
    ("cd", "The Manhole", "1991-03-22"),
    ("cd", "The Pro Yakyuu", ""),
    ("scd", "The Pro Yakyuu Super", ""),
    ("scd", "The Pro Yakyuu Super '94", ""),
    ("scd", "Super Real Mahjong PII-III Custom", ""),
    ("scd", "The TV Show", "1995-09-29"),
    ("acd", "The Atlas: Renaissance Voyager", "1994-03-04"),
]


def fetch(url, cache):
    name = re.sub(r"[^A-Za-z0-9.]+", "_", url)[-150:]
    if cache and (cache / name).exists():
        return (cache / name).read_text(encoding="utf-8")
    request = urllib.request.Request(url, headers={"User-Agent": "chronos-game-facts/1.0"})
    with urllib.request.urlopen(request, timeout=60) as response:
        text = response.read().decode("utf-8")
    if cache:
        (cache / name).write_text(text, encoding="utf-8")
    return text


def libretro(kind, system, cache):
    path = urllib.parse.quote(f"metadat/{kind}/{system}.dat")
    return fetch(f"https://raw.githubusercontent.com/libretro/libretro-database/{LIBRETRO_REVISION}/{path}", cache)


ROMAN = {"ii": "2", "iii": "3", "iv": "4", "vi": "6", "vii": "7", "viii": "8", "ix": "9"}


def key(title):
    """Spelling-insensitive form; the importer computes the same one in Rust."""
    text = unicodedata.normalize("NFKD", title.replace("×", "x").replace("²", "2")).lower()
    text = "".join(c for c in text if not unicodedata.combining(c)).replace("&", " and ")
    text = re.sub(r"['’`.]", "", text)
    words = [ROMAN.get(w, w) for w in re.findall(r"[a-z0-9]+", text)]
    words = [w for w in words if w not in ("the", "a", "an")] or words
    joined = "".join(words)
    for long, short in (("ou", "o"), ("oo", "o"), ("uu", "u"), ("wo", "o"), ("jy", "j")):
        joined = joined.replace(long, short)
    return joined


def base(name):
    title = re.split(r"\s*(?:\[|\((?=(?:Japan|USA|World|Europe|Hong Kong|Korea|Unknown)\b))", name)[0].strip()
    return re.sub(r"^(.*?), (The|A|An)(?= - |$)", r"\2 \1", title)


def plain(cell):
    cell = re.sub(r"<ref[^>]*/>|<ref.*?</ref>|<sup>.*?</sup>|\{\{efn.*", "", cell, flags=re.S)
    cell = re.sub(r"\[\[(?:[^\]|]*\|)?([^\]]*)\]\]", r"\1", cell)
    cell = re.sub(r"\{\{(?:nihongo|lang)[^|}]*\|([^|}]*)[^}]*\}\}", r"\1", cell)
    cell = re.sub(r"\{\{[^}]*\}\}|<[^>]+>|''+", "", cell)
    cell = re.sub(r"\s+", " ", cell.replace("&nbsp;", " ")).strip(" /•")
    return re.sub(r"\s*/\s*", " / ", re.sub(r" \(CD\)$", "", cell))


def date(cell):
    match = re.search(r"\{\{dts\|(?:format=\w+\|)?(\d{4})(?:\|(\d{1,2}))?(?:\|(\d{1,2}))?", cell)
    if match:
        return "-".join(p if i == 0 else p.zfill(2) for i, p in enumerate(match.groups()) if p)
    match = re.search(r"\b(19[89]\d|20\d\d)\b", re.sub(r"<ref.*?</ref>", "", cell, flags=re.S))
    return match.group(1) if match else ""


def wikipedia(cache):
    text = fetch(f"https://en.wikipedia.org/w/index.php?title=List_of_TurboGrafx-16_games&action=raw&oldid={WIKIPEDIA_REVISION}", cache)
    games = []
    for table in re.findall(r"\{\|class=\"wikitable(?! plainrowheaders sortable\"\n).*?\n\|\}", text, flags=re.S):
        for row in re.split(r"\n\|-[^\n]*", table.removesuffix("\n|}"))[1:]:
            cells = [c for c in re.split(r"\n\|(?!\})", "\n" + row.strip("\n")) if c.strip()]
            if len(cells) < 4 or row.lstrip().startswith("!"):
                continue
            kinds = {"HuCard": "hucard", "HuCard (PC-SG)": "hucard", "SuperGrafx": "sgx", "CD-ROM²": "cd",
                     "Super CD-ROM²": "scd", "Arcade CD-ROM²": "acd", "Game Express CD": "scd"}
            forms = [plain(form) for form in re.split(r"<br\s*/?>", cells[-1].split("|")[-1])]
            if not all(form in kinds for form in forms):
                print(f"unknown format {forms!r}: {cells[0][:80]!r}")
                continue
            names = list(dict.fromkeys(filter(None, (plain(n) for n in re.split(r"<br\s*/?>\s*•", cells[0])))))
            japan, america = (date(cells[2]), date(cells[3])) if len(cells) >= 5 else (date(cells[2]), "")
            for form in forms:  # A few rows describe a card and a CD version together.
                games.append({"kind": kinds[form], "names": list(names), "japan": japan, "america": america,
                              "genre": "", "players": "", "status": "", "note": ""})
    for kind, title, japan in MISSING:
        games.append({"kind": kind, "names": [title], "japan": japan, "america": "",
                      "genre": "", "players": "", "status": "", "note": ""})
    return games


def entries(dat):
    for block in re.findall(r"^game \((.*?)^\)", dat, flags=re.S | re.M):
        name = re.search(r'^\s+(?:name|comment) "([^"]*)"', block, flags=re.M)
        yield name.group(1), block


def family(kind):
    return "hucard" if kind in ("hucard", "sgx") else "cd"


def main():
    options = argparse.ArgumentParser()
    options.add_argument("output", type=pathlib.Path)
    options.add_argument("--cache", type=pathlib.Path)
    args = options.parse_args()
    if args.cache:
        args.cache.mkdir(parents=True, exist_ok=True)
    games = wikipedia(args.cache)
    index = {}
    for game in games:
        for name in game["names"]:
            index.setdefault((family(game["kind"]), key(name)), game)

    unmatched, guesses = [], []

    def find(group, title):
        title = ALIASES.get(title, title)
        wanted = key(title)
        if (group, wanted) in index:
            return index[group, wanted]
        if title.startswith(SEPARATE):
            return None

        def guess(found):
            guesses.append((title, index[group, found]["names"][0]))
            return index[group, found]

        digits = re.sub(r"\D", "", wanted)
        candidates = [k for g, k in index if g == group and re.sub(r"\D", "", k) == digits]
        close = difflib.get_close_matches(wanted, candidates, n=1, cutoff=0.88)
        if close:
            return guess(close[0])
        # Lists often omit a subtitle. Only whole segments may be dropped, so a
        # numbered sequel never matches the first game.
        segments = re.split(r" - |: ", title)
        for count in range(len(segments) - 1, 0, -1):
            if (group, key(" - ".join(segments[:count]))) in index:
                return guess(key(" - ".join(segments[:count])))
        shorter = {id(game): name for game in games if family(game["kind"]) == group
                   for name in game["names"] if ": " in name and key(name.split(": ")[0]) == wanted}
        if len(shorter) == 1:
            return guess(key(next(iter(shorter.values()))))
        return None

    checksums = []
    for system, group in ((HUCARD, "hucard"), (SUPERGRAFX, "hucard"), (CD, "cd")):
        for name, block in entries(libretro("redump" if group == "cd" else "no-intro", system, args.cache)):
            title = base(name)
            game = find(group, title)
            if game is None:
                unmatched.append((group, name))
            elif key(title) not in {key(n) for n in game["names"]}:
                game["names"].append(title)
                index[group, key(title)] = game
            if group == "hucard":
                checksums += [(crc.lower(), name) for crc in re.findall(r"\bcrc ([0-9A-Fa-f]{8})\b", block)]
    for system in (HUCARD, SUPERGRAFX):
        for kind, field, pattern in (("genre", "genre", r'genre "([^"]*)"'), ("maxusers", "players", r"users (\d+)")):
            for name, block in entries(libretro(kind, system, args.cache)):
                value, game = re.search(pattern, block), find("hucard", base(name))
                if value and game and not game[field]:
                    game[field] = GENRES.get(value.group(1), "") if field == "genre" else str(min(int(value.group(1)), 5))
    for (group, title), (status, note) in PROBLEMS.items():
        game = find(group, title)
        if game is None:
            unmatched.append((group, f"PROBLEM {title}"))
        else:
            game["status"], game["note"] = status, note
    listed = {game["names"][0]: game for game in games}
    for title, names in ENGLISH.items():
        listed[title]["names"] += names

    args.output.mkdir(parents=True, exist_ok=True)
    with open(args.output / "games.csv", "w", encoding="utf-8", newline="") as file:
        writer = csv.writer(file, lineterminator="\n")
        writer.writerow(["kind", "title", "aliases", "japan", "america", "genre", "players", "status", "note"])
        for game in sorted(games, key=lambda g: (g["names"][0].lower(), g["kind"])):
            writer.writerow([game["kind"], game["names"][0], "|".join(game["names"][1:]), game["japan"], game["america"],
                             game["genre"], game["players"], game["status"], game["note"]])
    with open(args.output / "hucards.csv", "w", encoding="utf-8", newline="") as file:
        writer = csv.writer(file, lineterminator="\n")
        writer.writerow(["crc32", "name"])
        writer.writerows(sorted(set(checksums)))
    print(f"{len(games)} listed games, {len(set(checksums))} HuCard checksums")
    print(f"with genre: {sum(1 for g in games if g['genre'])}, players: {sum(1 for g in games if g['players'])}, notes: {sum(1 for g in games if g['status'])}")
    print("\nMatched by similarity (check these):")
    for title, listed in sorted(set(guesses)):
        print(f"  {title}  ->  {listed}")
    print("\nUnmatched:")
    for group, name in sorted(set(unmatched)):
        print(f"  [{group}] {name}")


if __name__ == "__main__":
    main()
