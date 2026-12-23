//! Photos from Wikimedia Commons, and the questions asked to find them.
//!
//! What the library background and the banners share. There is one [`Commons`]
//! for both, because Wikimedia limits an address and not a feature: a pause it
//! asks for has to hold for everything that would ask it something.
//!
//! Two rules hold here:
//!
//! - **What arrives is untrusted.** Addresses must be Wikimedia's own, the
//!   download is bounded, and the picture is decoded under the artwork limits
//!   and written out again as a JPEG of ours before the webview sees it.
//! - **Every photo keeps its credit.** Most are CC BY or CC BY-SA, which is a
//!   condition of using them, so one whose author is unknown is passed over.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::library::artwork;
use crate::library::lyrics::percent_encode;
use crate::queue::Rng;
use crate::stream::http::{bounded, rows, Web};
use crate::stream::Refusal;

const API: &str =
    "https://commons.wikimedia.org/w/api.php?action=query&format=json&formatversion=2";

/// Shapes that fill a window or a banner without losing most of the picture.
const WIDE: std::ops::RangeInclusive<f64> = 1.3..=2.4;

const MAX_LIST_BYTES: u64 = 2 * 1024 * 1024;
const MAX_PHOTO_BYTES: u64 = 12 * 1024 * 1024;

/// What a photo has to be like for the place it is wanted in.
#[derive(Debug, Clone, Copy)]
pub struct Shape {
    /// Width asked for, in pixels. Wikimedia keeps some sizes ready, 1280 and
    /// 1920 among them.
    pub width: u64,
    /// Narrowest original worth having.
    pub at_least: u64,
    pub wide: bool,
}

/// One photo and who made it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Photo {
    pub title: String,
    pub author: String,
    pub license: String,
    /// Its page on Commons, which carries the full credit.
    pub page: String,
    /// The picture itself.
    pub url: String,
}

/// What the webview is told: a file it may read, and the credit to show.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Shown {
    pub path: String,
    pub title: String,
    pub author: String,
    pub license: String,
}

impl Photo {
    /// This photo as the webview gets it, saved in `dir` under `key`.
    pub fn shown(&self, dir: &Path, key: &str) -> Shown {
        Shown {
            path: file(dir, key).display().to_string(),
            title: self.title.clone(),
            author: self.author.clone(),
            license: self.license.clone(),
        }
    }
}

pub struct Commons {
    web: Web,
}

impl Commons {
    /// Sends nothing by existing.
    pub fn new() -> Self {
        Self { web: Web::new("Wikimedia", true) }
    }

    /// One question to a Wikimedia API.
    pub fn ask(&self, url: &str, max: u64) -> Result<Value, Refusal> {
        let answer = self.web.read(&self.web.get(url, max)?)?;
        // A search that is too busy says so in an answer of its own, under a
        // status that calls it a success. Read as an answer it would be "there
        // is no such artist".
        match answer.get("error").and_then(|e| e.get("code")).and_then(Value::as_str) {
            Some(code) => {
                tracing::debug!(code, "Wikimedia could not answer");
                Err(Refusal::passing("Wikimedia is busy. Try again"))
            }
            None => Ok(answer),
        }
    }

    /// Some of a category, from a random letter on. The whole of it would be a
    /// dozen requests for a list of which one photo is wanted.
    pub fn list(&self, category: &str, shape: Shape, rng: &mut Rng) -> Result<Vec<Photo>, Refusal> {
        let letter = char::from(b'A' + rng.below(26) as u8);
        let photos = self.list_from(category, shape, Some(letter))?;
        if photos.is_empty() {
            return self.list_from(category, shape, None);
        }
        Ok(photos)
    }

    fn list_from(
        &self,
        category: &str,
        shape: Shape,
        letter: Option<char>,
    ) -> Result<Vec<Photo>, Refusal> {
        let from = letter.map(|l| format!("&gcmstartsortkeyprefix={l}")).unwrap_or_default();
        let what = format!(
            "&generator=categorymembers&gcmtitle=Category:{}&gcmtype=file&gcmlimit=50{from}",
            percent_encode(category)
        );
        self.photos(&what, shape)
    }

    /// The file of this name, if it is there and may be used.
    pub fn named(&self, name: &str, shape: Shape) -> Result<Option<Photo>, Refusal> {
        let what = format!("&titles=File:{}", percent_encode(name));
        Ok(self.photos(&what, shape)?.into_iter().next())
    }

    fn photos(&self, what: &str, shape: Shape) -> Result<Vec<Photo>, Refusal> {
        let url = format!(
            "{API}{what}&prop=imageinfo&iiprop=url%7Csize%7Cmime%7Cextmetadata&iiurlwidth={}\
             &iiextmetadatafilter=LicenseShortName%7CArtist",
            shape.width
        );
        Ok(photos(&self.ask(&url, MAX_LIST_BYTES)?, shape))
    }

    /// Fetch one picture into `dir` and return its key.
    pub fn download(&self, photo: &Photo, dir: &Path) -> Result<String, Refusal> {
        // Checked again although `photos` did: the list has been on disk since.
        if !is_picture_address(&photo.url) {
            return Err("not a Wikimedia address".into());
        }
        let (bytes, from) = self.web.fetch(&photo.url, MAX_PHOTO_BYTES)?;
        if !is_picture_address(&from) {
            return Err("not a Wikimedia address".into());
        }
        let jpeg = artwork::to_background(&bytes).ok_or("That photo could not be read")?;
        let key = artwork::art_key(&jpeg);
        let saved = std::fs::create_dir_all(dir).and_then(|()| replace(&file(dir, &key), &jpeg));
        saved.map_err(|e| {
            tracing::warn!(error = %e, "could not save a photo");
            // Passing: trying other photos would download them for nothing.
            Refusal::passing("The photo could not be saved")
        })?;
        Ok(key)
    }

    /// Stand in for having no connection: refuse before sending.
    #[cfg(test)]
    pub fn unreachable() -> Self {
        let commons = Self::new();
        let _ = commons.web.rest(std::time::Duration::from_secs(600));
        commons
    }
}

/// The usable photos in an answer.
fn photos(answer: &Value, shape: Shape) -> Vec<Photo> {
    let Some(query) = answer.get("query") else { return Vec::new() };
    rows(query, "pages").iter().filter_map(|page| photo(page, shape)).collect()
}

pub fn photo(page: &Value, shape: Shape) -> Option<Photo> {
    let info = rows(page, "imageinfo").first()?;
    let field = |name: &str| info.get(name).and_then(Value::as_str);
    let (width, height) = (info.get("width")?.as_u64()?, info.get("height")?.as_u64()?);
    if field("mime") != Some("image/jpeg") || width < shape.at_least || height == 0 {
        return None;
    }
    if shape.wide && !WIDE.contains(&(width as f64 / height as f64)) {
        return None;
    }

    let meta = |name: &str| {
        let value = info.get("extmetadata")?.get(name)?.get("value")?.as_str()?;
        bounded(Some(plain(value)), 120)
    };
    let license = meta("LicenseShortName").filter(|license| is_usable(license))?;
    let author = meta("Artist")?;

    let url = field("thumburl").filter(|url| is_picture_address(url))?.to_string();
    let source = field("descriptionurl").filter(|url| is_page(url))?.to_string();
    let name = page.get("title")?.as_str()?.trim_start_matches("File:");
    let name = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
    Some(Photo { title: bounded(Some(name.to_string()), 120)?, author, license, page: source, url })
}

/// Whether a licence allows the use made of a photo here. Commons takes no
/// others, but its metadata is typed by hand.
fn is_usable(license: &str) -> bool {
    let known = ["CC BY", "CC0", "Public domain", "FAL"].iter().any(|l| license.starts_with(l));
    known && !license.contains("NC") && !license.contains("ND")
}

fn host(url: &str) -> Option<&str> {
    url.strip_prefix("https://")?.split(['/', '?', '#']).next()
}

fn is_picture_address(url: &str) -> bool {
    matches!(host(url), Some("upload.wikimedia.org" | "thumb.wikimedia.org"))
}

pub fn is_page(url: &str) -> bool {
    url.starts_with("https://commons.wikimedia.org/wiki/File:")
}

/// The text of a scrap of HTML: Commons writes an author as a link.
fn plain(html: &str) -> String {
    let mut text = String::with_capacity(html.len());
    let mut in_tag = false;
    for c in html.chars() {
        match c {
            '<' => in_tag = true,
            '>' if in_tag => in_tag = false,
            c if !in_tag => text.push(c),
            _ => {}
        }
    }
    // The ampersand last, or `&amp;lt;` would be decoded twice.
    for (entity, c) in [
        ("&lt;", "<"),
        ("&gt;", ">"),
        ("&quot;", "\""),
        ("&#39;", "'"),
        ("&#039;", "'"),
        ("&nbsp;", " "),
        ("&#160;", " "),
        ("&amp;", "&"),
    ] {
        text = text.replace(entity, c);
    }
    text
}

pub fn file(dir: &Path, key: &str) -> PathBuf {
    // The key is read back from disk, so it is held to its shape: anything
    // else names a file that is not there.
    let ours = key.len() == 16 && key.bytes().all(|b| b.is_ascii_hexdigit());
    dir.join(if ours { format!("{key}.jpg") } else { "none".to_string() })
}

/// Write beside the target and rename over it, so no half-written file is read.
pub fn replace(target: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let temp = target.with_extension("tmp");
    std::fs::write(&temp, bytes)?;
    std::fs::rename(&temp, target)
}

/// Delete every photo in `dir` that is not one of `keep`, and nothing else
/// that is there. One that will not go stays for the next time.
pub fn sweep(dir: &Path, keep: &[&str]) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        let key = path.file_stem().and_then(|s| s.to_str()).unwrap_or_default();
        if !keep.contains(&key) && path == file(dir, key) {
            let _ = std::fs::remove_file(&path);
        }
    }
}

/// Unix seconds.
pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |since| since.as_secs())
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use serde_json::json;

    const SCREEN: Shape = Shape { width: 1920, at_least: 1920, wide: true };

    /// An answer's entry for one file, as Commons sends it.
    fn entry(name: &str, width: u64, height: u64, license: &str) -> Value {
        json!({
            "title": format!("File:{name}.jpg"),
            "imageinfo": [{
                "width": width, "height": height, "mime": "image/jpeg",
                "thumburl": format!("https://thumb.wikimedia.org/x/1920px-{name}.jpg?utm=1"),
                "descriptionurl": format!("https://commons.wikimedia.org/wiki/File:{name}.jpg"),
                "extmetadata": {
                    "LicenseShortName": { "value": license },
                    "Artist": { "value": "<a href=\"//x\" title=\"User:A\">Ana &amp; Ben</a>" }
                }
            }]
        })
    }

    pub fn some_photo(name: &str) -> Photo {
        photo(&entry(name, 4000, 2600, "CC BY 4.0"), SCREEN).expect("a usable photo")
    }

    #[test]
    fn a_photo_carries_its_credit_as_plain_text() {
        let photo = some_photo("Brass_band");
        assert_eq!(photo.title, "Brass_band");
        assert_eq!(photo.author, "Ana & Ben");
        assert_eq!(photo.license, "CC BY 4.0");
        assert_eq!(photo.page, "https://commons.wikimedia.org/wiki/File:Brass_band.jpg");
    }

    #[test]
    fn only_wide_large_and_free_photos_are_used() {
        let answer = json!({ "query": { "pages": [
            entry("Good", 4000, 2600, "CC BY-SA 4.0"),
            entry("Upright", 2600, 4000, "CC BY-SA 4.0"),
            entry("Small", 1200, 800, "CC BY-SA 4.0"),
            entry("Strip", 8000, 1000, "CC BY-SA 4.0"),
            entry("NotFree", 4000, 2600, "CC BY-NC 4.0"),
            entry("Unknown", 4000, 2600, "All rights reserved"),
            { "title": "File:Broken.jpg" }
        ] } });
        let titles = |shape| -> Vec<String> {
            photos(&answer, shape).into_iter().map(|p| p.title).collect()
        };
        assert_eq!(titles(SCREEN), ["Good"]);
        // A portrait of one person is welcome where the shape does not matter.
        let any = Shape { wide: false, at_least: 1000, ..SCREEN };
        assert_eq!(titles(any), ["Good", "Upright", "Small", "Strip"]);
        assert!(photos(&json!({ "error": { "code": "busy" } }), SCREEN).is_empty());
    }

    #[test]
    fn a_photo_without_an_author_is_passed_over() {
        let mut page = entry("Nameless", 4000, 2600, "CC BY 4.0");
        page["imageinfo"][0]["extmetadata"]["Artist"]["value"] = json!("<span></span>");
        assert_eq!(photo(&page, SCREEN), None);
    }

    #[test]
    fn only_wikimedias_own_addresses_are_followed() {
        assert!(is_picture_address("https://upload.wikimedia.org/a.jpg"));
        for bad in [
            "http://upload.wikimedia.org/a.jpg",
            "https://upload.wikimedia.org.evil.example/a.jpg",
            "https://evil.example/upload.wikimedia.org/a.jpg",
            "https://upload.wikimedia.org@evil.example/a.jpg",
            "file:///C:/a.jpg",
        ] {
            assert!(!is_picture_address(bad), "{bad} must be refused");
        }
        let mut page = entry("Elsewhere", 4000, 2600, "CC0");
        page["imageinfo"][0]["descriptionurl"] = json!("https://evil.example/wiki/File:A.jpg");
        assert_eq!(photo(&page, SCREEN), None);
    }

    #[test]
    fn the_sweep_keeps_the_photos_in_use_and_what_is_not_ours() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (keep, old) = ("00000000000000aa", "00000000000000bb");
        for name in [&format!("{keep}.jpg"), &format!("{old}.jpg"), "holiday.jpg", "list.json"] {
            std::fs::write(dir.path().join(name), b"x").expect("a file");
        }
        sweep(dir.path(), &[keep]);
        let left = |name: &str| dir.path().join(name).exists();
        assert!(left(&format!("{keep}.jpg")) && left("holiday.jpg") && left("list.json"));
        assert!(!left(&format!("{old}.jpg")));
    }

    #[test]
    fn a_key_from_a_tampered_list_cannot_leave_the_directory() {
        let dir = Path::new("cache");
        assert_eq!(file(dir, "..\\..\\secret"), dir.join("none"));
        assert_eq!(file(dir, ""), dir.join("none"));
    }
}
