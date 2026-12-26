//! What a file name says about a game: its title, region, language, and whether
//! it is a translation or a copy to avoid. Understands the common collection
//! styles (No-Intro, Redump, TOSEC and GoodTools) and plain hand-made names.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Region {
    Usa,
    World,
    Europe,
    Japan,
    Other,
    #[default]
    Unknown,
}

impl Region {
    pub fn is_western(self) -> bool {
        matches!(self, Self::Usa | Self::World | Self::Europe)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Language {
    /// Released in English, including Japanese releases that are in English.
    English,
    /// Made English by fans.
    Translated,
    Japanese,
    #[default]
    Unknown,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ParsedName {
    pub title: String,
    pub region: Region,
    pub language: Language,
    /// Reasons to prefer another copy: a bad dump, a prototype, and so on.
    pub faults: Vec<&'static str>,
    pub revision: Vec<u32>,
    pub verified: bool,
    /// Taken from a later digital release rather than the original.
    pub rerelease: bool,
}

/// Closest plain letter for accented and full-width characters.
fn plain(c: char) -> Option<char> {
    Some(match c {
        '\u{300}'..='\u{36f}' => return None,
        '\u{ff01}'..='\u{ff5e}' => char::from_u32(c as u32 - 0xfee0)?,
        'à'..='å' | 'ā' | 'ă' => 'a',
        'À'..='Å' | 'Ā' | 'Ă' => 'A',
        'è'..='ë' | 'ē' | 'ĕ' => 'e',
        'È'..='Ë' | 'Ē' | 'Ĕ' => 'E',
        'ì'..='ï' | 'ī' | 'ĭ' => 'i',
        'Ì'..='Ï' | 'Ī' | 'Ĭ' => 'I',
        'ò'..='ö' | 'ø' | 'ō' | 'ŏ' => 'o',
        'Ò'..='Ö' | 'Ø' | 'Ō' | 'Ŏ' => 'O',
        'ù'..='ü' | 'ū' | 'ŭ' => 'u',
        'Ù'..='Ü' | 'Ū' | 'Ŭ' => 'U',
        'ñ' => 'n',
        'Ñ' => 'N',
        'ç' => 'c',
        'Ç' => 'C',
        'ý' | 'ÿ' => 'y',
        'Ý' => 'Y',
        '×' => 'x',
        '¹' => '1',
        '²' => '2',
        '³' => '3',
        '‘' | '’' | '´' => '\'',
        '–' | '—' => '-',
        '\u{a0}' | '\u{3000}' => ' ',
        _ => c,
    })
}

pub fn unaccented(text: &str) -> String {
    text.chars().filter_map(plain).collect()
}

/// Spelling-insensitive form used to recognise the same title written
/// differently. `tools/build-game-facts.py` computes the same form.
pub fn key(title: &str) -> String {
    let text = unaccented(title).to_lowercase().replace('&', " and ").replace('½', "1 2");
    let text: String = text.chars().filter(|c| !matches!(c, '\'' | '`' | '.')).collect();
    let words: Vec<&str> = text.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    let significant: Vec<&str> = words.iter().copied().filter(|w| !matches!(*w, "the" | "a" | "an")).collect();
    let words = if significant.is_empty() { words } else { significant };
    let mut joined: String = words
        .into_iter()
        .map(|word| match word {
            "ii" => "2",
            "iii" => "3",
            "iv" => "4",
            "vi" => "6",
            "vii" => "7",
            "viii" => "8",
            "ix" => "9",
            other => other,
        })
        .collect();
    for (long, short) in [("ou", "o"), ("oo", "o"), ("uu", "u"), ("wo", "o"), ("jy", "j")] {
        joined = joined.replace(long, short);
    }
    joined
}

/// Form used for alphabetical order: articles do not count.
pub fn sort_key(title: &str) -> String {
    let lower = unaccented(title).to_lowercase();
    let trimmed = lower.trim_start_matches(|c: char| !c.is_alphanumeric());
    ["the ", "a ", "an "].iter().find_map(|article| trimmed.strip_prefix(article)).unwrap_or(trimmed).to_owned()
}

fn region(code: &str) -> Option<Region> {
    Some(match code {
        "usa" | "us" | "u" | "ntsc-u" | "north america" | "america" => Region::Usa,
        "world" | "w" => Region::World,
        "europe" | "eu" | "e" | "eur" | "uk" | "france" | "germany" | "spain" => Region::Europe,
        "japan" | "jp" | "j" | "jpn" | "ntsc-j" => Region::Japan,
        "korea" | "asia" | "china" | "hong kong" | "taiwan" | "brazil" | "australia" => Region::Other,
        _ => return None,
    })
}

const LANGUAGES: [&str; 23] = [
    "en", "ja", "fr", "de", "es", "it", "nl", "pt", "sv", "no", "da", "fi", "zh", "ko", "pl", "ru", "cs", "hu", "el",
    "tr", "ar", "he", "ca",
];
const OTHER_TRANSLATIONS: [&str; 14] = [
    "fre", "fra", "french", "spa", "esp", "spanish", "ger", "german", "ita", "italian", "por", "bra", "rus", "chi",
];

fn is_date(tag: &str) -> bool {
    let mut parts = tag.split(['-', '.']);
    let year = parts.next().unwrap_or("");
    year.len() == 4
        && (year.starts_with("19") || year.starts_with("20"))
        && year.bytes().skip(2).all(|b| b.is_ascii_digit() || b == b'x')
        && parts.all(|part| part.len() == 2 && part.bytes().all(|b| b.is_ascii_digit() || b == b'x'))
}

/// `rev 1`, `rev a`, `v1.02`, `version 2`.
fn revision(tag: &str) -> Option<Vec<u32>> {
    let rest = ["revision ", "version ", "rev ", "rev", "v"].iter().find_map(|prefix| tag.strip_prefix(prefix))?.trim();
    if let [letter @ b'a'..=b'z'] = rest.as_bytes() {
        return Some(vec![u32::from(letter - b'a') + 1]);
    }
    let numbers: Option<Vec<u32>> = rest.split('.').map(|part| part.parse().ok()).collect();
    numbers.filter(|numbers| !numbers.is_empty())
}

impl ParsedName {
    fn fault(&mut self, fault: &'static str) {
        if !self.faults.contains(&fault) {
            self.faults.push(fault);
        }
    }

    /// Take in one bracketed note. Returns false if it means nothing here, in
    /// which case it may be part of the title.
    fn read_tag(&mut self, tag: &str, square: bool) -> bool {
        let tag = tag.trim().to_lowercase();
        let parts: Vec<&str> = tag.split([',', '/', '+']).map(str::trim).filter(|part| !part.is_empty()).collect();
        if parts.is_empty() {
            return true;
        }
        let codes: Vec<&str> = match tag.as_str() {
            "ju" | "uj" => vec!["j", "u"],
            "ue" | "eu" if tag == "ue" => vec!["u", "e"],
            _ => parts.clone(),
        };
        if let Some(regions) = codes.iter().map(|code| region(code)).collect::<Option<Vec<_>>>() {
            let order = [Region::Usa, Region::World, Region::Europe, Region::Japan, Region::Other];
            self.region = order.into_iter().find(|region| regions.contains(region)).unwrap_or_default();
            return true;
        }
        if parts.iter().flat_map(|part| part.split('-')).all(|part| LANGUAGES.contains(&part)) {
            if self.language != Language::Translated {
                self.language = if parts.iter().any(|part| part.starts_with("en")) { Language::English } else { Language::Japanese };
            }
            return true;
        }
        let words: Vec<&str> = tag.split(|c: char| !c.is_alphanumeric()).filter(|word| !word.is_empty()).collect();
        let marked = ["t-", "t+", "tr "].iter().any(|prefix| tag.starts_with(prefix)) || words.iter().any(|w| w.starts_with("translat"));
        let english = words.iter().any(|word| matches!(*word, "english" | "eng" | "en") || (marked && word.starts_with("eng")));
        if english || marked {
            let foreign = !english && words.iter().any(|word| OTHER_TRANSLATIONS.iter().any(|other| word.starts_with(other)));
            if foreign {
                self.fault("translated into another language");
            } else {
                self.language = Language::Translated;
                if let Some(version) = words.iter().position(|word| word.starts_with('v') && word[1..].parse::<u32>().is_ok()) {
                    self.revision = words[version..].iter().map_while(|word| word.trim_start_matches('v').parse().ok()).collect();
                }
            }
            return true;
        }
        if is_date(&tag) {
            return true;
        }
        if let Some(revision) = revision(&tag) {
            self.revision = revision;
            return true;
        }
        if square {
            let bytes = tag.as_bytes();
            let coded = bytes.len() <= 3 && bytes[1..].iter().all(|b| b.is_ascii_alphanumeric());
            match bytes[0] {
                b'!' => self.verified = true,
                b'b' if coded => self.fault("bad dump"),
                b'o' if coded => self.fault("overdump"),
                b'h' if coded => self.fault("hack"),
                b'p' if coded => self.fault("pirate copy"),
                b'a' if coded => self.fault("alternate dump"),
                _ if tag.contains("hack") => self.fault("hack"),
                _ => {}
            }
            return true; // Square brackets never hold part of a title.
        }
        let has = |word: &str| words.contains(&word);
        if has("beta") || has("alpha") {
            self.fault("beta");
        } else if has("proto") || has("prototype") {
            self.fault("prototype");
        } else if has("demo") || has("sample") || has("trial") || has("kiosk") || has("taikenban") {
            self.fault("demo");
        } else if has("hack") {
            self.fault("hack");
        } else if has("pirate") {
            self.fault("pirate copy");
        } else if has("alt") || has("alternate") {
            self.fault("alternate dump");
        } else if has("console") || has("mini") || has("collection") || has("switch") || has("wii") {
            self.rerelease = true;
        } else if !["unl", "unlicensed", "aftermarket", "homebrew", "enhanced", "hucard", "turbochip", "tg16", "pce", "sgx", "disc", "disk", "cd"]
            .iter()
            .any(|word| has(word))
        {
            return false;
        }
        true
    }
}

/// "Legendary Axe, The" is how collections sort it, not how it is written.
fn restore_article(title: &str) -> String {
    let (main, subtitle) = title.find(" - ").map_or((title, ""), |at| title.split_at(at));
    for article in ["The", "A", "An"] {
        if let Some(rest) = main.strip_suffix(article).and_then(|rest| rest.strip_suffix(", ")) {
            return format!("{article} {rest}{subtitle}");
        }
    }
    title.to_owned()
}

fn tidy(title: &str) -> String {
    let title = if title.contains(' ') { title.to_owned() } else { title.replace('_', " ") };
    let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
    restore_article(title.trim_matches(|c: char| matches!(c, '-' | '_' | ' ' | ',')))
}

/// Interpret a file name without its extension.
pub fn parse(stem: &str) -> ParsedName {
    let mut parsed = ParsedName::default();
    let (mut title, mut rest, mut title_done) = (String::new(), stem, false);
    while let Some(open) = rest.find(['(', '[']) {
        let square = rest[open..].starts_with('[');
        let Some(length) = rest[open..].find(if square { ']' } else { ')' }) else { break };
        let tag = &rest[open + 1..open + length];
        if !title_done {
            title.push_str(&rest[..open]);
        }
        if parsed.read_tag(tag, square) {
            title_done = title_done || !title.trim().is_empty();
        } else if !title_done {
            title.push_str(&rest[open..=open + length]);
        }
        rest = &rest[open + length + 1..];
    }
    if !title_done {
        title.push_str(rest);
    }
    parsed.title = tidy(&title);
    if parsed.title.is_empty() {
        parsed.title = tidy(stem);
    }
    if parsed.language == Language::Unknown {
        parsed.language = match parsed.region {
            Region::Usa | Region::World | Region::Europe => Language::English,
            Region::Japan => Language::Japanese,
            Region::Other | Region::Unknown => Language::Unknown,
        };
    }
    parsed
}

/// "01 - Favourites" sorts first but should read "Favourites". Only up to three
/// digits followed by punctuation count, so "1943 Kai" and "21 Emon" are kept.
pub fn order_prefix(name: &str) -> Option<(u32, &str)> {
    let digits = name.bytes().take_while(u8::is_ascii_digit).count();
    if !(1..=3).contains(&digits) {
        return None;
    }
    let rest = &name[digits..];
    let title = [" - ", ". ", ") ", "_", "- "].iter().find_map(|separator| rest.strip_prefix(separator))?;
    let title = title.trim();
    (!title.is_empty()).then(|| (name[..digits].parse().unwrap(), title))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collection_names_give_clean_titles_and_regions() {
        for (name, title, region, language) in [
            ("Blazing Lazers (USA)", "Blazing Lazers", Region::Usa, Language::English),
            ("Legendary Axe, The (USA)", "The Legendary Axe", Region::Usa, Language::English),
            ("Addams Family, The - Bonus (USA)", "The Addams Family - Bonus", Region::Usa, Language::English),
            ("Deep Blue - Kaitei Shinwa (Japan) (En)", "Deep Blue - Kaitei Shinwa", Region::Japan, Language::English),
            ("21 Emon - Mezase! Hotel Ou (Japan)", "21 Emon - Mezase! Hotel Ou", Region::Japan, Language::Japanese),
            ("Devil's Crush (USA, Europe) (Wii U Virtual Console)", "Devil's Crush", Region::Usa, Language::English),
            ("Aero Blasters (J)", "Aero Blasters", Region::Japan, Language::Japanese),
            ("Ys Book I & II (1990)(Hudson)(US)", "Ys Book I & II", Region::Usa, Language::English),
            ("4 in 1 Super CD (Gate of Thunder) (USA)", "4 in 1 Super CD (Gate of Thunder)", Region::Usa, Language::English),
            ("R-Type", "R-Type", Region::Unknown, Language::Unknown),
            ("Gate_of_Thunder", "Gate of Thunder", Region::Unknown, Language::Unknown),
            ("Game (unfinished", "Game (unfinished", Region::Unknown, Language::Unknown),
        ] {
            let parsed = parse(name);
            assert_eq!((parsed.title.as_str(), parsed.region, parsed.language), (title, region, language), "{name}");
            assert!(parsed.faults.is_empty(), "{name}: {:?}", parsed.faults);
        }
    }

    #[test]
    fn recognises_english_fan_translations_in_common_styles() {
        for name in [
            "Ys IV - The Dawn of Ys (Japan) [T-En by Burnt Lasagna v1.01]",
            "Ys IV - The Dawn of Ys (J) [T+Eng1.01_Burnt Lasagna]",
            "Ys IV - The Dawn of Ys (1993)(Hudson)(JP)[tr en]",
            "Ys IV - The Dawn of Ys (English Translation)",
            "Ys IV - The Dawn of Ys (Japan) (Translated En)",
            "Ys IV - The Dawn of Ys [English]",
        ] {
            let parsed = parse(name);
            assert_eq!(parsed.title, "Ys IV - The Dawn of Ys", "{name}");
            assert_eq!(parsed.language, Language::Translated, "{name}");
        }
        assert_eq!(parse("Ys IV (Japan) [T-En by X v1.01]").revision, [1, 1]);
        let french = parse("Ys IV (Japan) [T-Fre by X]");
        assert_ne!(french.language, Language::Translated);
        assert_eq!(french.faults, ["translated into another language"]);
    }

    #[test]
    fn notes_copies_worth_avoiding() {
        for (name, fault) in [
            ("Game (USA) (Beta)", "beta"),
            ("Game (Japan) (Proto)", "prototype"),
            ("Game (Japan) (Taikenban)", "demo"),
            ("Game (J) [b1]", "bad dump"),
            ("Game (J) [o1]", "overdump"),
            ("Game (J) [h1C]", "hack"),
            ("Game (USA) (Alt)", "alternate dump"),
        ] {
            assert_eq!(parse(name).faults, [fault], "{name}");
            assert_eq!(parse(name).title, "Game", "{name}");
        }
        assert!(parse("Game (J) [!]").verified);
        assert_eq!(parse("Game (Japan) (Rev 1)").revision, [1]);
        assert_eq!(parse("Game (Japan) (Rev B)").revision, [2]);
    }

    #[test]
    fn keys_ignore_spelling_differences() {
        for (a, b) in [
            ("Chō Aniki", "Chou Aniki"),
            ("Daimakaimura", "Daimakaimura"),
            ("Cho\u{304} Aniki", "Cho Aniki"),
            ("The Legendary Axe II", "Legendary Axe 2"),
            ("Bonk's Adventure", "Bonks Adventure"),
            ("21 Emon: Mezase! Hotel Ō", "21 Emon - Mezase! Hotel Ou"),
            ("Rock & Roll", "Rock and Roll"),
            ("Ｒ－ＴＹＰＥ", "R-Type"),
            ("Ranma ½", "Ranma 1-2"),
            ("Linda³", "Linda^3"),
            ("Aýa", "Aya"),
        ] {
            assert_eq!(key(a), key(b), "{a} / {b}");
        }
        assert_ne!(key("Neutopia"), key("Neutopia II"));
        assert_ne!(key("悪魔城ドラキュラ"), key("沙羅曼蛇"));
        assert_eq!(key("The"), "the");
        assert_eq!(sort_key("The Legendary Axe"), "legendary axe");
    }

    #[test]
    fn order_prefixes_do_not_eat_numeric_titles() {
        assert_eq!(order_prefix("01 - Favourites"), Some((1, "Favourites")));
        assert_eq!(order_prefix("2. Shooters"), Some((2, "Shooters")));
        for name in ["1943 Kai", "21 Emon", "3x3 Eyes", "1552 - Tenka Tairan", "4 in 1", "007"] {
            assert_eq!(order_prefix(name), None, "{name}");
        }
    }
}
