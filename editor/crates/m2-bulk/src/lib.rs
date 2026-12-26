//! Turn a folder of games into a complete USB library for the PC Engine Mini,
//! CoreGrafx Mini or TurboGrafx-16 Mini.
//!
//! [`scan`] finds the games, [`plan`] proposes titles, folders and covers as a
//! spreadsheet the user can change, and [`apply`] brings the library in line
//! with it. `docs/BULK-IMPORT.md` describes the whole process.
pub mod apply;
pub mod check;
pub mod choose;
pub mod covers;
mod dates;
pub mod drive;
pub mod facts;
pub mod hucard;
pub mod menu;
pub mod names;
pub mod plan;
mod roms;
pub mod scan;
pub mod setup;

/// Something to show while work is going on.
pub enum Event<'a> {
    Step(&'a str),
    /// Something that may need attention, although work goes on.
    Note(&'a str),
    Game { done: usize, total: usize, title: &'a str, doing: &'a str },
}

/// "1 game", "12 games".
pub fn plural(count: usize, thing: &str) -> String {
    format!("{count} {thing}{}", if count == 1 { "" } else { "s" })
}

/// Break long lines between words, which a console window would cut anywhere.
pub fn wrap(text: &str) -> String {
    const WIDTH: usize = 78;
    let mut lines = Vec::new();
    for line in text.split('\n') {
        if line.chars().count() <= WIDTH {
            lines.push(line.to_owned());
            continue;
        }
        let indent = " ".repeat(line.bytes().take_while(|byte| *byte == b' ').count());
        let mut current = indent.clone();
        for word in line.split_whitespace() {
            if current.len() > indent.len() {
                if current.chars().count() + 1 + word.chars().count() > WIDTH {
                    lines.push(std::mem::replace(&mut current, indent.clone()));
                } else {
                    current.push(' ');
                }
            }
            current.push_str(word);
        }
        lines.push(current);
    }
    lines.join("\n")
}

/// Called from several threads at once.
pub type Progress<'a> = &'a (dyn Fn(Event<'_>) + Sync);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_lines_break_between_words() {
        let text = format!("{}end\n\nshort", "word ".repeat(20));
        assert_eq!(wrap(&text), format!("{}\n{}end\n\nshort", ["word"; 15].join(" "), "word ".repeat(5)));
        assert_eq!(wrap("  --usb  DRIVE\n"), "  --usb  DRIVE\n");
        assert_eq!(wrap(&format!("  {}", "word ".repeat(16))), format!("  {}\n  word", ["word"; 15].join(" ")));
        let path = format!("Saved to {}", "x".repeat(100)); // Never cut.
        assert_eq!(wrap(&path), path.replacen("to ", "to\n", 1));
        assert_eq!((plural(1, "game"), plural(0, "game")), ("1 game".into(), "0 games".into()));
    }
}
