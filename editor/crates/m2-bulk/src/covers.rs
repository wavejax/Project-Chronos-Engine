//! Finding and fitting cover art.
use crate::{
    facts::{Facts, Kind},
    names::{key, parse, unaccented, Language, ParsedName},
    scan::{is_picture, Source},
};
use anyhow::{Context, Result};
use image::{imageops, DynamicImage, ImageReader, Rgba, RgbaImage};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
};

/// Menu artwork is square unless a game uses the wide double-CD case.
pub const SIZE: u32 = 240;

/// Thumbnail collections replace characters that file systems reject.
fn file_key(stem: &str) -> String {
    unaccented(stem).to_lowercase().chars().map(|c| if r#"&*/:`<>?\|""#.contains(c) { '_' } else { c }).collect()
}
fn stem(path: &Path) -> String {
    path.file_stem().unwrap_or_default().to_string_lossy().into_owned()
}

struct Picture {
    path: PathBuf,
    name: ParsedName,
    for_cd: bool,
}

/// Pictures by file name and by the title in it.
#[derive(Default)]
pub struct Index {
    pictures: Vec<Picture>,
    by_name: HashMap<String, Vec<usize>>,
    by_title: HashMap<String, Vec<usize>>,
    /// By position in the game table, for titles with other subtitles.
    by_game: HashMap<usize, Vec<usize>>,
}

impl Index {
    pub fn new(pictures: impl IntoIterator<Item = PathBuf>) -> Self {
        let mut index = Self::default();
        for path in pictures {
            let (number, stem) = (index.pictures.len(), stem(&path));
            let name = parse(&stem);
            index.by_name.entry(file_key(&stem)).or_default().push(number);
            index.by_title.entry(key(&name.title)).or_default().push(number);
            for game in [true, false].into_iter().filter_map(|is_cd| Facts::bundled().find(is_cd, &name.title)) {
                index.by_game.entry(game).or_default().push(number);
            }
            let folders = path.parent().unwrap_or(Path::new("")).to_string_lossy().to_lowercase();
            let for_cd = folders.split(|c: char| !c.is_alphanumeric()).any(|word| matches!(word, "cd" | "cdrom" | "cdrom2" | "scd"));
            index.pictures.push(Picture { path, name, for_cd });
        }
        index
    }

    /// Every picture in a folder and the folders inside it.
    pub fn read(directory: &Path) -> Result<Self> {
        fn walk(directory: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
            let mut entries = fs::read_dir(directory)
                .with_context(|| format!("Open cover folder {}", directory.display()))?
                .collect::<Result<Vec<_>, _>>()?;
            entries.sort_by_key(|entry| entry.file_name());
            for entry in entries {
                let path = entry.path();
                if path.is_dir() {
                    walk(&path, out)?;
                } else if is_picture(&path) {
                    out.push(path);
                }
            }
            Ok(())
        }
        let mut pictures = Vec::new();
        walk(directory, &mut pictures)?;
        Ok(Self::new(pictures))
    }

    pub fn len(&self) -> usize {
        self.pictures.len()
    }
    pub fn is_empty(&self) -> bool {
        self.pictures.is_empty()
    }

    /// A picture with the game's file name, else one for the same title in any
    /// region, preferring the game's own region and then English art.
    pub fn find(&self, source: &Source, facts: &Facts) -> Option<&Path> {
        let best = |numbers: &Vec<usize>| {
            numbers.iter().map(|number| &self.pictures[*number]).min_by_key(|picture| {
                (
                    picture.for_cd != source.is_cd(),
                    picture.name.region != source.name.region,
                    picture.name.language != Language::English,
                    !picture.name.faults.is_empty(),
                    picture.path.as_os_str().len(),
                    &picture.path,
                )
            })
        };
        let own = source.stem();
        let mut titles = vec![source.name.title.clone()];
        if let Some(fact) = source.fact {
            titles.push(facts.games[fact].title.clone());
            titles.extend(facts.games[fact].aliases.iter().cloned());
        }
        self.by_name
            .get(&file_key(&own))
            .and_then(best)
            .or_else(|| titles.iter().find_map(|title| self.by_title.get(&key(title)).and_then(best)))
            .or_else(|| self.by_game.get(&source.fact?).and_then(best))
            .map(|picture| picture.path.as_path())
    }
}

/// Art kept with the game: the same file name, or a cover in its own folder.
pub fn beside(source: &Source, pictures: &[PathBuf]) -> Option<PathBuf> {
    let wanted = file_key(&source.stem());
    let same_folder = |picture: &&PathBuf| picture.parent() == source.path.parent();
    if let Some(picture) = pictures.iter().filter(same_folder).find(|picture| file_key(&stem(picture)) == wanted) {
        return Some(picture.clone());
    }
    let folder = source.own_folder.as_deref()?;
    let inside: Vec<&PathBuf> = pictures.iter().filter(|picture| picture.starts_with(folder)).collect();
    ["cover", "front", "box", "folder", "boxart"]
        .iter()
        .find_map(|word| inside.iter().find(|picture| key(&stem(picture)).contains(word)))
        .or(if inside.len() == 1 { inside.first() } else { None })
        .map(|picture| picture.to_path_buf())
}

pub fn open(path: &Path) -> Result<DynamicImage> {
    let mut reader = ImageReader::open(path)
        .and_then(ImageReader::with_guessed_format)
        .with_context(|| format!("Open {}", path.display()))?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(12_000);
    limits.max_image_height = Some(12_000);
    reader.limits(limits);
    reader.decode().with_context(|| format!("{} is not a usable picture", path.display()))
}

/// Average colour around the edge, darkened so the art stands out against it.
fn surround(image: &RgbaImage) -> Rgba<u8> {
    let (w, h) = image.dimensions();
    let edge = (0..w).flat_map(|x| [(x, 0), (x, h - 1)]).chain((0..h).flat_map(|y| [(0, y), (w - 1, y)]));
    let (mut sum, mut count) = ([0u64; 3], 0u64);
    for (x, y) in edge {
        let pixel = image.get_pixel(x, y);
        (0..3).for_each(|i| sum[i] += u64::from(pixel[i]) * u64::from(pixel[3]) / 255);
        count += 1;
    }
    let shade = |total: u64| (total / count.max(1) * 6 / 10) as u8;
    Rgba([shade(sum[0]), shade(sum[1]), shade(sum[2]), 255])
}

/// Fill the case with the art. Shapes close to it are stretched slightly;
/// anything else is shown whole on a matching background instead of distorted.
pub fn fit(image: &DynamicImage, width: u32, height: u32) -> RgbaImage {
    let image = image.to_rgba8();
    let mut out = RgbaImage::from_pixel(width, height, surround(&image));
    let (w, h) = (f64::from(image.width()), f64::from(image.height()));
    let scale = (f64::from(width) / w).min(f64::from(height) / h);
    let shape = (w / h) / (f64::from(width) / f64::from(height));
    let (new_width, new_height) = if (0.88..=1.14).contains(&shape) {
        (width, height)
    } else {
        (((w * scale).round() as u32).clamp(1, width), ((h * scale).round() as u32).clamp(1, height))
    };
    let resized = imageops::resize(&image, new_width, new_height, imageops::FilterType::Lanczos3);
    imageops::overlay(&mut out, &resized, i64::from((width - new_width) / 2), i64::from((height - new_height) / 2));
    out
}

fn draw(image: &mut RgbaImage, text: &str, size: u32, top: u32, colour: [u8; 3]) -> Result<()> {
    let mask = m2_publish::fonts::text_mask(text, size)?;
    let left = i64::from(image.width()) / 2 - i64::from(mask.width) / 2;
    for y in 0..mask.height {
        for x in 0..mask.width {
            let (at_x, at_y) = (left + i64::from(x), i64::from(top + y));
            if at_x < 0 || at_x >= i64::from(image.width()) || at_y >= i64::from(image.height()) {
                continue;
            }
            let alpha = u32::from(mask.pixels[(y * mask.width + x) as usize]);
            let pixel = image.get_pixel_mut(at_x as u32, at_y as u32);
            for i in 0..3 {
                pixel[i] = ((u32::from(colour[i]) * alpha + u32::from(pixel[i]) * (255 - alpha)) / 255) as u8;
            }
        }
    }
    Ok(())
}

fn wrap(text: &str, size: u32, width: u32) -> Result<Vec<String>> {
    let fits = |line: &str| Ok::<bool, anyhow::Error>(m2_publish::fonts::text_mask(line, size)?.width <= width);
    let mut lines: Vec<String> = Vec::new();
    for word in text.split_whitespace() {
        if let Some(last) = lines.last_mut() {
            let joined = format!("{last} {word}");
            if fits(&joined)? {
                *last = joined;
                continue;
            }
        }
        lines.push(word.to_owned());
    }
    Ok(lines)
}

/// Readable stand-in for a game without art: its title on a coloured card.
pub fn placeholder(title: &str, kind: Kind, width: u32, height: u32) -> Result<RgbaImage> {
    let base = match kind {
        Kind::HuCard => [38, 70, 128],
        Kind::SuperGrafx => [96, 58, 120],
        Kind::Cd => [34, 98, 92],
        Kind::SuperCd => [128, 62, 40],
        Kind::ArcadeCd => [120, 36, 58],
    };
    let mut image = RgbaImage::from_fn(width, height, |x, y| {
        let border = x < 3 || y < 3 || x >= width - 3 || y >= height - 3;
        let light = if border { 150 } else { 110 - 60 * y / height };
        let shade = |c: u32| (c * light / 100).min(255) as u8;
        Rgba([shade(base[0]), shade(base[1]), shade(base[2]), 255])
    });
    draw(&mut image, kind.label(), 14, 12, [210, 214, 226])?;
    let space = width - 24;
    for size in [30, 26, 22, 18, 15] {
        let lines = wrap(title, size, space)?;
        let pitch = size + size / 4;
        let total = lines.len() as u32 * pitch;
        let widest = lines.iter().map(|line| m2_publish::fonts::text_mask(line, size).map(|mask| mask.width)).collect::<Result<Vec<_>, _>>()?;
        if (total <= height - 60 && widest.iter().all(|width| *width <= space)) || size == 15 {
            let top = 36 + (height - 48).saturating_sub(total) / 2;
            for (index, line) in lines.iter().enumerate() {
                draw(&mut image, line, size, top + index as u32 * pitch, [255, 255, 255])?;
            }
            break;
        }
    }
    Ok(image)
}

/// Folder art made from up to four of its games.
pub fn mosaic(covers: &[RgbaImage]) -> RgbaImage {
    if let [only] = covers {
        return imageops::resize(only, SIZE, SIZE, imageops::FilterType::Lanczos3);
    }
    let mut out = RgbaImage::from_pixel(SIZE, SIZE, Rgba([24, 26, 34, 255]));
    let half = SIZE / 2;
    for (index, cover) in covers.iter().take(4).enumerate() {
        let tile = imageops::resize(cover, half - 3, half - 3, imageops::FilterType::Lanczos3);
        let (column, row) = (index as i64 % 2, index as i64 / 2);
        imageops::overlay(&mut out, &tile, 2 + column * i64::from(half), 2 + row * i64::from(half));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scan::Format;

    fn source(path: &str, own_folder: Option<&str>) -> Source {
        let path = PathBuf::from(path);
        let is_cd = path.extension().unwrap() == "cue";
        let name = parse(&stem(&path));
        Source {
            fact: Facts::bundled().find(is_cd, &name.title),
            format: if is_cd { Format::Cue } else { Format::HuCard },
            name,
            path,
            menu: vec![],
            own_folder: own_folder.map(PathBuf::from),
            changes: vec![],
        }
    }

    #[test]
    fn finds_art_by_file_name_then_title_then_regional_title() {
        let index = Index::new(
            ["PCE/Blazing Lazers (USA).png", "PCE/Gunhed (Japan).png", "PCE/Rock _ Roll (Japan).png", "PCE/Neutopia (USA).png", "CD/Bonk 3 - Bonk's Big Adventure (USA).png", "PCE/Bonk 3 - Bonk's Big Adventure (USA).png"]
                .map(PathBuf::from),
        );
        let facts = Facts::bundled();
        let find = |path: &str| index.find(&source(path, None), facts).map(|path| path.to_string_lossy().replace('\\', "/"));
        assert_eq!(find("Gunhed (Japan).pce").unwrap(), "PCE/Gunhed (Japan).png");
        assert_eq!(find("Gunhed (Japan) [T-En by X].pce").unwrap(), "PCE/Gunhed (Japan).png");
        assert_eq!(find("Blazing Lazers.pce").unwrap(), "PCE/Blazing Lazers (USA).png");
        assert_eq!(find("Rock & Roll (Japan).pce").unwrap(), "PCE/Rock _ Roll (Japan).png");
        assert_eq!(find("Neutopia - Frey no Shou (Japan).pce").unwrap(), "PCE/Neutopia (USA).png");
        assert_eq!(find("Bonk 3 - Bonk's Big Adventure (USA).cue").unwrap(), "CD/Bonk 3 - Bonk's Big Adventure (USA).png");
        assert_eq!(find("Bonk 3 - Bonk's Big Adventure (USA).pce").unwrap(), "PCE/Bonk 3 - Bonk's Big Adventure (USA).png");
        assert_eq!(find("Unknown Homebrew.pce"), None);

        let index = Index::new(["Wallaby!! - Usagi no Kuni no Kangaroo Race (Japan).png", "F1 Circus (Japan).png", "F1 Circus '92 - The Speed of Sound (Japan).png"].map(PathBuf::from));
        let find = |path: &str| index.find(&source(path, None), facts).map(|path| path.to_string_lossy().into_owned());
        assert_eq!(find("Wallaby!! (Japan).pce").unwrap(), "Wallaby!! - Usagi no Kuni no Kangaroo Race (Japan).png");
        assert_eq!(find("F1 Circus '92 (Japan).pce").unwrap(), "F1 Circus '92 - The Speed of Sound (Japan).png");
        assert_eq!(find("F1 Circus '91 - World Championship (Japan).pce"), None);
    }

    #[test]
    fn art_kept_with_a_game_is_recognised() {
        let pictures: Vec<PathBuf> = ["RPG/Ys/scan-back.jpg", "RPG/Ys/scan-front.jpg", "RPG/Lone/art.png", "RPG/Neutopia.png", "RPG/Folder.png"].map(PathBuf::from).to_vec();
        let find = |path: &str, own| beside(&source(path, own), &pictures).map(|path| path.to_string_lossy().replace('\\', "/"));
        assert_eq!(find("RPG/Ys/Ys.cue", Some("RPG/Ys")).unwrap(), "RPG/Ys/scan-front.jpg");
        assert_eq!(find("RPG/Lone/Lone.cue", Some("RPG/Lone")).unwrap(), "RPG/Lone/art.png");
        assert_eq!(find("RPG/Neutopia.pce", None).unwrap(), "RPG/Neutopia.png");
        assert_eq!(find("RPG/Dungeon Explorer.pce", None), None);
    }

    #[test]
    fn tall_boxes_are_shown_whole_and_near_squares_fill_the_case() {
        let red = Rgba([255, 0, 0, 255]);
        let tall = DynamicImage::ImageRgba8(RgbaImage::from_pixel(100, 200, red));
        let fitted = fit(&tall, 240, 240);
        assert_eq!(fitted.dimensions(), (240, 240));
        assert_eq!(*fitted.get_pixel(120, 120), red);
        assert_eq!(*fitted.get_pixel(5, 120), Rgba([153, 0, 0, 255]));
        let near = DynamicImage::ImageRgba8(RgbaImage::from_pixel(500, 480, red));
        assert_eq!(*fit(&near, 240, 240).get_pixel(0, 0), red);
        let clear = DynamicImage::ImageRgba8(RgbaImage::new(10, 10));
        assert!(fit(&clear, 280, 240).pixels().all(|pixel| pixel[3] == 255));
    }

    #[test]
    fn placeholders_show_long_and_japanese_titles() {
        for title in ["R-Type", "Downtown Nekketsu Koushinkyoku - Soreyuke Daiundoukai", "悪魔城ドラキュラX 血の輪廻", "Supercalifragilisticexpialidocious"] {
            for kind in Kind::ALL {
                let image = placeholder(title, kind, SIZE, SIZE).unwrap();
                assert!(image.pixels().filter(|pixel| pixel[0] > 240 && pixel[1] > 240).count() > 60, "{title}");
            }
        }
        assert_eq!(mosaic(&[]).dimensions(), (SIZE, SIZE));
        assert_eq!(mosaic(&vec![RgbaImage::new(240, 240); 3]).dimensions(), (SIZE, SIZE));
    }
}
