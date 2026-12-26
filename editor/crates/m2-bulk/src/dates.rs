//! Release dates are kept as `1990`, `1990-04` or `1990-04-27`, which sort
//! correctly as text. Spreadsheets save them in their own way instead, such as
//! `Apr-90` or `4/27/1990`.

fn parts(text: &str) -> Vec<&str> {
    text.split(['/', '.', '-', ' ', ',']).filter(|part| !part.is_empty()).collect()
}

fn number(text: &str) -> Option<u32> {
    text.parse().ok()
}

fn month(text: &str) -> Option<u32> {
    const MONTHS: [&str; 12] = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];
    let text = text.to_lowercase();
    number(&text).or_else(|| MONTHS.iter().zip(1..).find(|(name, _)| text.starts_with(*name)).map(|(_, month)| month))
}

fn year(text: &str) -> Option<u32> {
    match number(text).filter(|_| text.len() >= 2)? {
        year @ 0..=29 => Some(2000 + year),
        year @ 30..=99 => Some(1900 + year),
        year => Some(year),
    }
}

fn read(text: &str, day_first: bool) -> Option<(u32, Option<u32>, Option<u32>)> {
    let date = match parts(text)[..] {
        [y] if y.len() == 4 => (number(y)?, None, None),
        [y, m] if y.len() == 4 => (number(y)?, Some(month(m)?), None),
        [m, y] => (year(y)?, Some(month(m)?), None),
        [y, m, d] if y.len() == 4 => (number(y)?, Some(month(m)?), Some(number(d)?)),
        [d, m, y] if day_first || number(m).is_none() => (year(y)?, Some(month(m)?), Some(number(d)?)),
        [m, d, y] => (year(y)?, Some(month(m)?), Some(number(d)?)),
        _ => return None,
    };
    let within = |value: Option<u32>, last: u32| value.map_or(true, |value| (1..=last).contains(&value));
    ((1970..2100).contains(&date.0) && within(date.1, 12) && within(date.2, 31)).then_some(date)
}

/// Whether these dates have the day before the month. Some of them show it.
pub fn day_first<'a>(mut dates: impl Iterator<Item = &'a str>) -> bool {
    dates.any(|text| matches!(parts(text)[..], [first, _, _] if first.len() <= 2 && number(first).is_some_and(|first| first > 12)))
}

/// Anything that is not a date stays as it is.
pub fn restore(text: &str, day_first: bool) -> String {
    match read(text, day_first) {
        Some((year, Some(month), Some(day))) => format!("{year}-{month:02}-{day:02}"),
        Some((year, Some(month), None)) => format!("{year}-{month:02}"),
        Some((year, None, _)) => year.to_string(),
        None => text.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_changed_by_a_spreadsheet_are_restored() {
        for (text, date) in [
            ("1990", "1990"), ("1990-04", "1990-04"), ("1990-04-27", "1990-04-27"), ("Apr-90", "1990-04"), ("04/1990", "1990-04"),
            ("4/27/1990", "1990-04-27"), ("4/7/1990", "1990-04-07"), ("27-Apr-90", "1990-04-27"), ("1990/4/7", "1990-04-07"),
            ("", ""), ("soon", "soon"), ("13/13/1990", "13/13/1990"), ("1/2", "1/2"),
        ] {
            assert_eq!(restore(text, false), date, "{text}");
        }
        assert_eq!(restore("7/4/1990", true), "1990-04-07");
        assert!(day_first(["7/4/1990", "27/4/1990"].into_iter()));
        assert!(!day_first(["1990-04-27", "4/27/1990", "Apr-90", "1990"].into_iter()));
    }
}
