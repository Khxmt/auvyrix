//! What a saved file is called.
//!
//! Every part of the name was written by a stranger and becomes a path on the
//! listener's disk, so each is reduced to something Windows accepts as one plain
//! name before the parts are put together.

use std::path::{Component, Path, PathBuf};

/// Longest path made. The classic limit is 260, and some of the programs that
/// will open these files still have it.
const MAX_PATH_CHARS: usize = 240;

const MAX_ARTIST_CHARS: usize = 50;
const MAX_ALBUM_CHARS: usize = 70;
const MAX_TITLE_CHARS: usize = 80;

/// What a file is named after.
#[derive(Debug, Clone, Copy)]
pub struct Named<'a> {
    pub artist: &'a str,
    pub album: &'a str,
    pub title: &'a str,
    pub number: u32,
    /// Tracks in the album, which decides how many digits a number has.
    pub total: u32,
    pub extension: &'a str,
}

/// `<root>\<artist>\<album>\<number> <title>.<extension>`, or `None` when that
/// cannot be made to stay under `root`.
pub fn path_for(root: &Path, named: &Named) -> Option<PathBuf> {
    let folder = root
        .join(plain(named.artist, MAX_ARTIST_CHARS).unwrap_or_else(|| "Unknown artist".into()))
        .join(plain(named.album, MAX_ALBUM_CHARS).unwrap_or_else(|| "Unknown album".into()));
    let extension: String =
        named.extension.chars().filter(char::is_ascii_alphanumeric).take(5).collect();

    let title = plain(named.title, MAX_TITLE_CHARS).unwrap_or_else(|| "Untitled".into());
    let stem = if starts_with_number(&title, named.number) {
        title
    } else {
        let digits = if named.total >= 100 { 3 } else { 2 };
        format!("{:0digits$} {title}", named.number)
    };
    // The title gives way when the folder is already deep. ` (12)` may follow.
    let taken = folder.as_os_str().len() + extension.len() + 7;
    let room = MAX_PATH_CHARS.checked_sub(taken).filter(|room| *room >= 8)?;
    let stem = plain(&stem, room)?;

    let path = folder.join(format!("{stem}.{extension}"));
    is_inside(root, &path).then_some(path)
}

/// `path`, or the first of `name (2)`, `name (3)` that is free. What is already
/// there is never written over.
pub fn free_name(path: &Path) -> Option<PathBuf> {
    if !path.exists() {
        return Some(path.to_path_buf());
    }
    let stem = path.file_stem()?.to_str()?;
    let extension = path.extension()?.to_str()?;
    (2..100)
        .map(|n| path.with_file_name(format!("{stem} ({n}).{extension}")))
        .find(|path| !path.exists())
}

/// `text` as one name Windows takes literally, or `None` when nothing is left.
fn plain(text: &str, max: usize) -> Option<String> {
    let mut out = String::new();
    for c in text.chars() {
        match c {
            '/' | '\\' | '|' | ':' => out.push('-'),
            '"' => out.push('\''),
            '<' | '>' | '?' | '*' => {}
            c if c.is_control() || is_invisible(c) => {}
            c if c.is_whitespace() => {
                if !out.ends_with(' ') {
                    out.push(' ');
                }
            }
            c => out.push(c),
        }
    }
    let kept: String = out.trim_start().chars().take(max).collect();
    // Windows drops a dot or space at the end by itself, so that two names
    // become one and `..` becomes a way out.
    let kept = kept.trim_end_matches(['.', ' ']);
    if kept.is_empty() {
        return None;
    }
    // `NUL.flac` is still the device.
    let before_dot = kept.split('.').next().unwrap_or(kept).trim_end().to_uppercase();
    let device = matches!(before_dot.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || before_dot.strip_prefix("COM").or(before_dot.strip_prefix("LPT")).is_some_and(|n| {
            let mut n = n.chars();
            n.next().is_some_and(|c| c.is_ascii_digit() || "¹²³".contains(c)) && n.next().is_none()
        });
    Some(if device { format!("_{kept}") } else { kept.to_string() })
}

/// Characters that take no room but change how a name reads, such as the one
/// that writes the rest of it backwards.
fn is_invisible(c: char) -> bool {
    matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2069}' | '\u{FEFF}')
}

/// Titles that came with their number are not given a second one.
fn starts_with_number(title: &str, number: u32) -> bool {
    let digits: String = title.chars().take_while(char::is_ascii_digit).collect();
    !digits.is_empty() && digits.parse() == Ok(number)
}

fn is_inside(root: &Path, path: &Path) -> bool {
    path.strip_prefix(root)
        .is_ok_and(|rest| rest.components().all(|part| matches!(part, Component::Normal(_))))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named<'a>(artist: &'a str, album: &'a str, title: &'a str) -> Named<'a> {
        Named { artist, album, title, number: 3, total: 12, extension: "flac" }
    }

    fn name_of(title: &str) -> String {
        let path = path_for(Path::new("root"), &named("A", "B", title)).expect("a path");
        path.file_name().and_then(|name| name.to_str()).expect("a name").to_string()
    }

    #[test]
    fn an_ordinary_track_is_filed_by_artist_and_album() {
        let path = path_for(Path::new("root"), &named("Phish", "1997-11-17 Denver", "Ghost"));
        let expected = Path::new("root").join("Phish").join("1997-11-17 Denver");
        assert_eq!(path, Some(expected.join("03 Ghost.flac")));
        assert_eq!(name_of("03 Ghost"), "03 Ghost.flac", "it brought its own number");
        assert_eq!(name_of("30 Days"), "03 30 Days.flac", "that is not its number");
        let long = Named { total: 140, ..named("A", "B", "C") };
        let path = path_for(Path::new("root"), &long).expect("a path");
        assert!(path.ends_with("003 C.flac"));
    }

    #[test]
    fn no_name_leaves_the_folder_or_means_something_else() {
        let root = Path::new("root");
        for hostile in [
            "..",
            "../..",
            "..\\..\\Windows",
            "C:\\Windows\\a",
            "/etc/passwd",
            "\\\\nas\\share",
            ".",
            " . ",
            "",
            "\u{202E}cafl.exe",
            "a\0b",
            "x:stream",
            "???",
        ] {
            let path = path_for(root, &named(hostile, hostile, hostile)).expect("a path");
            assert!(is_inside(root, &path), "{hostile:?} became {path:?}");
            assert_eq!(path.components().count(), 4, "{hostile:?} became {path:?}");
            let text = path.to_string_lossy();
            assert!(!text.contains([':', '?', '\u{202E}', '\0']), "{hostile:?} became {text:?}");
        }
    }

    #[test]
    fn device_names_and_trailing_dots_are_made_harmless() {
        for (from, to) in [
            ("CON", "_CON"),
            ("nul.txt", "_nul.txt"),
            ("Com1", "_Com1"),
            ("LPT¹", "_LPT¹"),
            ("Con Air", "Con Air"),
            ("COM10", "COM10"),
            ("Live...", "Live"),
            ("AC/DC", "AC-DC"),
            ("What?", "What"),
        ] {
            assert_eq!(plain(from, 80).as_deref(), Some(to), "{from}");
        }
    }

    #[test]
    fn a_long_name_is_cut_and_a_folder_too_deep_is_refused() {
        let long = "word ".repeat(200);
        let path = path_for(Path::new("root"), &named(&long, &long, &long)).expect("a path");
        assert!(path.as_os_str().len() <= MAX_PATH_CHARS);
        let deep = PathBuf::from("d".repeat(120));
        let path = path_for(&deep, &named(&long, &long, &long));
        assert!(path.is_none_or(|path| path.as_os_str().len() <= MAX_PATH_CHARS));
        assert_eq!(path_for(Path::new(&"d".repeat(239)), &named("A", "B", "C")), None);
    }

    #[test]
    fn a_name_that_is_taken_gets_a_number() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("01 Song.flac");
        assert_eq!(free_name(&path).as_ref(), Some(&path));
        std::fs::write(&path, b"mine").expect("writing");
        assert_eq!(free_name(&path), Some(dir.path().join("01 Song (2).flac")));
    }
}
