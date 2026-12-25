//! Where the links on the Credits page lead, and the Ko-fi one on General.
//!
//! The page names a thing and the address is built here, for the reason
//! `commands::stream_open_page` takes no address: the shell opens programs as
//! readily as pages. What the libraries are is not known here. The list is
//! `src/lib/credits/libraries.json`, made by `tools/gen_credits.mjs`.

use serde::Deserialize;

/// Something credited, as the webview names it.
#[derive(Debug, Deserialize)]
#[serde(tag = "from", rename_all = "snake_case")]
pub enum Credit {
    /// A Rust library, on crates.io.
    Crate { name: String, version: String },
    /// A JavaScript package, on npm.
    Npm { name: String, version: String },
    /// One of [`PROJECTS`].
    Project { name: String },
}

/// What is in neither registry: this program, what comes inside a library, and
/// the services Auvyrix asks.
const PROJECTS: [(&str, &str); 14] = [
    ("auvyrix", "https://github.com/Khxmt/auvyrix"),
    ("issues", "https://github.com/Khxmt/auvyrix/issues"),
    ("kofi", "https://ko-fi.com/khxmt"),
    ("sqlite", "https://www.sqlite.org/copyright.html"),
    ("rust", "https://www.rust-lang.org/"),
    ("webview2", "https://www.nuget.org/packages/Microsoft.Web.WebView2"),
    ("archive", "https://archive.org/"),
    ("jamendo", "https://www.jamendo.com/"),
    ("lrclib", "https://lrclib.net/"),
    ("commons", "https://commons.wikimedia.org/"),
    ("wikidata", "https://www.wikidata.org/"),
    ("itunes", "https://www.apple.com/itunes/"),
    ("musicbrainz", "https://musicbrainz.org/"),
    ("coverart", "https://coverartarchive.org/"),
];

/// The page of `credit`, or `None` for a name that could not be one.
pub fn page_url(credit: &Credit) -> Option<String> {
    match credit {
        Credit::Crate { name, version } => (is_word(name) && is_word(version))
            .then(|| format!("https://crates.io/crates/{name}/{version}")),
        Credit::Npm { name, version } => {
            // A package may be in a scope: `@tauri-apps/api`.
            let known = match name.strip_prefix('@').and_then(|scoped| scoped.split_once('/')) {
                Some((scope, rest)) => is_word(scope) && is_word(rest),
                None => is_word(name),
            };
            (known && is_word(version))
                .then(|| format!("https://www.npmjs.com/package/{name}/v/{version}"))
        }
        Credit::Project { name } => {
            PROJECTS.iter().find(|(id, _)| id == name).map(|(_, url)| (*url).to_string())
        }
    }
}

/// Whether `text` is one step of a path and cannot be read as anything else.
fn is_word(text: &str) -> bool {
    text.len() <= 100
        && text.starts_with(|c: char| c.is_ascii_alphanumeric())
        && text.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '+'))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn library(from: &str, name: &str, version: &str) -> Option<String> {
        let credit = serde_json::json!({ "from": from, "name": name, "version": version });
        page_url(&serde_json::from_value(credit).expect("a credit"))
    }

    #[test]
    fn a_library_leads_to_the_version_in_use() {
        assert_eq!(
            library("crate", "symphonia-core", "0.6.1").as_deref(),
            Some("https://crates.io/crates/symphonia-core/0.6.1")
        );
        assert_eq!(
            library("npm", "@tauri-apps/api", "2.13.0").as_deref(),
            Some("https://www.npmjs.com/package/@tauri-apps/api/v/2.13.0")
        );
    }

    /// Written out, because a slip here sends someone's money to a stranger.
    #[test]
    fn the_support_link_leads_to_the_right_page() {
        assert_eq!(library("project", "kofi", "").as_deref(), Some("https://ko-fi.com/khxmt"));
    }

    #[test]
    fn a_name_cannot_lead_anywhere_else() {
        for name in ["", "..", "../x", "a/b", "a?b", "a#b", "a b", "a%2fb", "@a", "@/b", "@a/../b"]
        {
            assert_eq!(library("crate", name, "1.0.0"), None, "crate {name}");
            assert_eq!(library("npm", name, "1.0.0"), None, "npm {name}");
        }
        assert_eq!(library("crate", "serde", "../../x"), None);
        assert_eq!(library("project", "https://example.com", ""), None);
    }

    /// The generated list is what the page sends, so every entry must open.
    #[test]
    fn every_listed_library_has_a_page() {
        #[derive(Deserialize)]
        struct List {
            libraries: Vec<Credit>,
        }
        let list: List = serde_json::from_str(include_str!("../../src/lib/credits/libraries.json"))
            .expect("the list");
        assert!(!list.libraries.is_empty());
        for credit in &list.libraries {
            let url = page_url(credit);
            assert!(url.is_some_and(|u| u.starts_with("https://")), "no page for {credit:?}");
        }
    }
}
