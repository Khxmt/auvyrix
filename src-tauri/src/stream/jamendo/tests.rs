//! Against answers Jamendo really gave on 2026-12-23, cut down, with the ID
//! taken out. Codes 6 and 11 were not provoked: those are the refusal of a
//! wrong ID with another number in it.

use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use super::super::archive::Archive;
use super::super::covers::Covers;
use super::super::opener::{StreamOpener, Streams};
use super::super::testing::{flac, quick, BadServer, Faults};
use super::super::transfer::Cache;
use super::*;
use crate::audio::decoder::pattern_value;
use crate::audio::engine::{Engine, EngineCommand, EngineSnapshot, PlayState};
use crate::library::Library;

const SEARCH: &str = include_str!("../fixtures/jamendo_search.json");
const ALBUM: &str = include_str!("../fixtures/jamendo_album.json");
const SINGLE: &str = include_str!("../fixtures/jamendo_single.json");
const POPULAR: &str = include_str!("../fixtures/jamendo_popular.json");
const NEW: &str = include_str!("../fixtures/jamendo_new.json");
const NONE: &str = include_str!("../fixtures/jamendo_none.json");
const BAD_ID: &str = include_str!("../fixtures/jamendo_bad_id.json");
const BAD_PARAM: &str = include_str!("../fixtures/jamendo_bad_param.json");

const ID: &str = "0secret0ID0";
const ALBUM_KEY: &str = "jamendo/a104336";
const TODAY: &str = "2026-12-23";

/// An answer as it would come to somebody with [`ID`], from a server at `base`.
/// Jamendo repeats the ID in it.
fn told(answer: &str, base: &str) -> String {
    answer
        .replace("https://prod-1.storage.jamendo.com/", &format!("{base}/audio/"))
        .replace("https://usercontent.jamendo.com", &format!("{base}/picture"))
        .replace("REMOVED", ID)
        .replace("app-test", &format!("app-{ID}"))
}

fn refusal(code: u32) -> Vec<u8> {
    BAD_ID.replace("\"code\": 5", &format!("\"code\": {code}")).into_bytes()
}

fn serving(answer: &str) -> (BadServer, Jamendo) {
    let server = BadServer::serving(Vec::new());
    let answer = told(answer, &server.base);
    server.replace(answer.into_bytes(), "\"one\"");
    let jamendo = Jamendo::at(&server.base, false, FIRST_WAIT, Some(ID.into()));
    (server, jamendo)
}

fn album(jamendo: &Jamendo, key: &str) -> StreamAlbum {
    jamendo.album(key, PreferId::Original, &|_| false).expect("the album")
}

fn altered(answer: &str, change: impl Fn(&mut Value)) -> String {
    let mut value: Value = serde_json::from_str(answer).expect("a fixture");
    change(&mut value["results"][0]);
    value.to_string()
}

#[test]
fn a_search_is_a_list_of_albums_with_the_track_that_matched() {
    let (server, jamendo) = serving(SEARCH);
    let page = jamendo.search("  Love  Me & you ", None).expect("results");
    assert_eq!(page.items.len(), 4);
    let first = &page.items[0];
    assert_eq!((first.key.as_str(), first.title.as_str()), ("jamendo/a173220", "LOS DIAS GRISES"));
    assert_eq!((first.artist.as_str(), first.date.as_str()), ("Javier de Lucas", "2017-12-15"));
    assert_eq!(first.source, "Tu amor me hace grande");
    assert_eq!((page.total, page.cursor), (None, None), "four rows are not a full page");

    jamendo.search("love me & you", None).expect("remembered");
    let asked = server.requests();
    assert_eq!(asked.len(), 1);
    assert!(asked[0].0.starts_with("/tracks/?client_id="), "{}", asked[0].0);
    assert!(asked[0].0.contains("&search=love%20me%20%26%20you&groupby=album_id&"));
    assert!(!asked[0].0.contains("order="), "it would lose the relevance");

    jamendo.search("love me & you", Some("3")).expect("another page");
    assert!(server.requests()[1].0.ends_with("&limit=50&offset=100"));
    for bad in ["0", "101", "x", "-1"] {
        assert!(jamendo.search("love", Some(bad)).is_err(), "{bad}");
    }
    assert_eq!(jamendo.search(" & ", None).expect("nothing"), StreamPage::default());
    assert_eq!(server.requests().len(), 2);

    // The picture came with the search, so it costs no question about the album.
    server.on("/picture", Some(b"a picture".to_vec()));
    let picture = jamendo.picture("jamendo/a173220").expect("an answer");
    assert_eq!(picture.as_deref(), Some(&b"a picture"[..]));
    assert!(server.requests()[2].0.contains("id=173220&width=300"));
}

#[test]
fn a_full_page_leads_to_the_next_one() {
    let mut value: Value = serde_json::from_str(SEARCH).expect("a fixture");
    let row = value["results"][0].clone();
    let numbered = (0..PAGE_ROWS).map(|n| {
        let mut row = row.clone();
        // One album twice, which a list cannot show.
        row["album_id"] = Value::from(n.max(1));
        row
    });
    value["results"] = numbered.collect();
    let (_server, jamendo) = serving(&value.to_string());
    let page = jamendo.search("love", None).expect("results");
    assert_eq!((page.items.len(), page.cursor.as_deref()), (PAGE_ROWS - 1, Some("2")));
    let last = jamendo.search("love", Some("100")).expect("results");
    assert_eq!(last.cursor, None);
}

#[test]
fn an_album_is_in_order_and_can_be_played_but_not_saved() {
    let (server, jamendo) = serving(ALBUM);
    let page = album(&jamendo, ALBUM_KEY);
    assert_eq!((page.title.as_str(), page.artist.as_str()), ("Season One", "WE ARE FM"));
    assert_eq!((page.source, page.date.as_str()), (SourceId::Jamendo, "2011-12-29"));
    assert_eq!(page.page_url, "https://www.jamendo.com/list/a104336");
    assert_eq!(
        page.license_url.as_deref(),
        Some("http://creativecommons.org/licenses/by-nc-sa/3.0/")
    );
    assert!(page.stream_only && page.formats.is_empty() && page.recording.is_none());
    let titles: Vec<&str> = page.tracks.iter().map(|t| t.title.as_str()).collect();
    assert_eq!(titles[..3], ["My World", "Dance", "No Words (Director's Cut)"]);
    assert_eq!((titles.len(), titles[9]), (10, "Press Record"));
    let first = &page.tracks[0];
    assert_eq!(first.key, "stream:jamendo/a104336/887208");
    assert_eq!((first.duration, first.format.as_str()), (202.0, "FLAC"));

    let key = StreamKey::parse(&first.key).expect("a key");
    let asset = jamendo.resolve(&key, PreferId::Original).expect("a file");
    assert!(asset.url.contains("trackid=887208&format=flac"));
    assert!(!asset.keep);
    let labels = jamendo.known_labels(&key).expect("labels");
    assert_eq!((labels.title.as_str(), labels.album.as_str()), ("My World", "Season One"));
    assert_eq!(server.requests().len(), 1, "the album had just been asked for");
    assert!(server.requests()[0].0.contains("&id=104336&audioformat=flac&imagesize=600"));

    let gone = StreamKey::new(SourceId::Jamendo, "a104336", "1");
    let refused = jamendo.resolve(&gone, PreferId::Original).expect_err("not on the album");
    assert!(refused.reason.contains("no longer available") && !refused.passing);
    // The smaller file is another question, and never the 96 kbps one.
    let smaller = jamendo.resolve(&key, PreferId::Smaller).expect("a file");
    assert_eq!(smaller.extension, "mp3");
    assert!(server.requests()[1].0.contains("&audioformat=mp32&"));
}

#[test]
fn a_single_is_an_album_of_one() {
    let (_server, jamendo) = serving(SINGLE);
    let page = album(&jamendo, "jamendo/a641166");
    assert_eq!(page.tracks.len(), 1);
    assert_eq!(
        (page.title.as_str(), page.tracks[0].title.as_str()),
        ("Broken Heart", "Broken Heart")
    );
}

#[test]
fn both_shelves_are_asked_for_once_an_hour() {
    for (shelf, answer, order) in
        [(ShelfId::Popular, POPULAR, "popularity_week"), (ShelfId::Newest, NEW, "releasedate_desc")]
    {
        let (server, jamendo) = serving(answer);
        let items = jamendo.shelf(shelf, TODAY).expect("a shelf");
        assert!(!items.is_empty() && items.iter().all(|item| item.key.starts_with("jamendo/a")));
        assert_eq!(jamendo.shelf(shelf, TODAY), Ok(items));
        assert_eq!(server.requests().len(), 1);
        assert!(server.requests()[0].0.contains(&format!("&order={order}&")));
        assert!(jamendo.shelf(ShelfId::Trending, TODAY).is_err(), "the Archive's");
        assert!(Archive::at(&server.base, false).shelf(shelf, TODAY).is_err(), "Jamendo's");
        assert_eq!(server.requests().len(), 1);
    }
}

#[test]
fn an_error_in_a_200_answer_is_an_error() {
    let (server, jamendo) = serving(BAD_PARAM);
    let refused = jamendo.search("love", None).expect_err("code 3");
    assert_eq!(refused, Refusal::passing("Jamendo could not answer"));
    assert_eq!(jamendo.status().problem, None, "nothing to do with the ID");

    server.replace(NONE.into(), "\"two\"");
    assert_eq!(jamendo.search("love", None).expect("no results").items, []);
    let gone = jamendo.album(ALBUM_KEY, PreferId::Original, &|_| false).expect_err("no rows");
    assert_eq!(gone, "This is no longer at Jamendo".into());

    for nonsense in ["[", "{}", r#"{"headers":{}}"#, r#"{"headers":{"code":[]}}"#] {
        server.replace(nonsense.into(), "\"three\"");
        assert!(jamendo.search("love me", None).is_err(), "{nonsense}");
    }
}

#[test]
fn a_wrong_id_is_reported_until_it_works() {
    let (server, jamendo) = serving(BAD_ID);
    let refused = jamendo.search("love", None).expect_err("code 5");
    assert!(refused.reason.contains("does not accept") && !refused.passing);
    assert_eq!(jamendo.status().problem, Some(refused.reason));
    server.replace(SEARCH.into(), "\"two\"");
    jamendo.search("love", None).expect("results");
    assert_eq!(jamendo.status(), JamendoStatus { has_id: true, problem: None });
}

#[test]
fn a_suspended_id_sends_nothing_more_until_it_is_changed() {
    let (server, jamendo) = serving("");
    server.replace(refusal(11), "\"two\"");
    assert!(jamendo.search("love", None).expect_err("code 11").reason.contains("suspended"));
    server.replace(SEARCH.into(), "\"three\"");
    assert!(jamendo.shelf(ShelfId::Popular, TODAY).is_err());
    assert!(jamendo.album(ALBUM_KEY, PreferId::Original, &|_| false).is_err());
    assert_eq!(server.requests().len(), 1);
    assert!(jamendo.status().problem.is_some_and(|problem| problem.contains("suspended")));

    jamendo.set_id(Some("another1"), |_| Ok(())).expect("a good one");
    jamendo.search("love", None).expect("results");
    assert!(server.requests()[2].0.contains("client_id=another1&"));
}

#[test]
fn too_many_requests_are_followed_by_none_and_the_wait_doubles() {
    let (server, jamendo) = serving("");
    server.replace(refusal(6), "\"two\"");
    let refused = jamendo.search("love", None).expect_err("code 6");
    assert!(refused.passing && refused.reason.contains("60 s"), "{refused:?}");
    server.replace(SEARCH.into(), "\"three\"");
    assert!(jamendo.search("love", None).is_err(), "still inside the minute");
    assert!(jamendo.shelf(ShelfId::Popular, TODAY).is_err());
    assert_eq!(server.requests().len(), 1);
    assert!(jamendo.status().problem.is_some_and(|problem| problem.contains("pause")));
    assert_eq!(*jamendo.next_wait.lock(), FIRST_WAIT * 2);

    // The same with a wait that can be waited for.
    let jamendo = Jamendo::at(&server.base, false, Duration::from_millis(1), Some(ID.into()));
    server.replace(refusal(6), "\"four\"");
    for doubled in [2, 4, 8] {
        jamendo.search("love", None).expect_err("code 6");
        assert_eq!(*jamendo.next_wait.lock(), Duration::from_millis(doubled));
        std::thread::sleep(Duration::from_millis(doubled));
    }
    *jamendo.next_wait.lock() = LONGEST_WAIT / 3 * 2;
    jamendo.search("love", None).expect_err("code 6");
    assert_eq!(*jamendo.next_wait.lock(), LONGEST_WAIT);

    let jamendo = Jamendo::at(&server.base, false, Duration::from_millis(1), Some(ID.into()));
    *jamendo.next_wait.lock() = LONGEST_WAIT;
    server.replace(SEARCH.into(), "\"five\"");
    jamendo.search("love", None).expect("results");
    assert_eq!(*jamendo.next_wait.lock(), Duration::from_millis(1), "it starts over");
}

#[test]
fn an_id_counts_once_it_was_tried_and_stored() {
    let server = BadServer::serving(BAD_ID.into());
    let jamendo = Jamendo::at(&server.base, false, FIRST_WAIT, None);
    assert_eq!(jamendo.status(), JamendoStatus { has_id: false, problem: None });
    let refused = jamendo.search("love", None).expect_err("no ID");
    assert!(refused.reason.contains("client ID of your own"));
    for bad in ["", "a b", "a&b=1", "é", "a/../b", &"x".repeat(65)] {
        let refused = jamendo.set_id(Some(bad), |_| panic!("stored {bad}"));
        assert_eq!(refused, Err(NOT_AN_ID.to_string()));
    }
    assert!(server.requests().is_empty(), "nothing is sent without one");

    let refused = jamendo.set_id(Some(ID), |_| panic!("stored a wrong one")).expect_err("code 5");
    assert!(refused.contains("does not accept"));
    assert!(!jamendo.status().has_id);

    server.replace(told(ALBUM, &server.base).into_bytes(), "\"two\"");
    jamendo.set_id(Some(ID), |_| Err("no room".into())).expect_err("not stored");
    assert!(!jamendo.status().has_id);
    let mut stored = None;
    jamendo
        .set_id(Some(&format!(" {ID}\r\n")), |id| {
            stored = id.map(str::to_string);
            Ok(())
        })
        .expect("a good one");
    assert_eq!(stored.as_deref(), Some(ID), "without what was copied along with it");
    album(&jamendo, ALBUM_KEY);

    // Addresses that name the old application go with it.
    jamendo.set_id(None, |id| id.map_or(Ok(()), |_| Err("not removed".into()))).expect("removing");
    assert!(!jamendo.status().has_id);
    assert!(jamendo.album(ALBUM_KEY, PreferId::Original, &|_| false).is_err());
}

#[test]
fn only_jamendos_own_addresses_are_followed() {
    for good in ["https://jamendo.com/x", "https://prod-1.storage.jamendo.com/?trackid=1"] {
        assert!(is_jamendo(good), "{good}");
    }
    for bad in [
        "http://prod-1.storage.jamendo.com/",
        "https://jamendo.com.example/",
        "https://notjamendo.com/",
        "https://jamendo.com@example.com/",
        "https://example.com\\.jamendo.com/",
        "https://example.com/.jamendo.com",
        "https://example.com?.jamendo.com",
        "https://jamendo.com:8443/",
        "https:///.jamendo.com",
        "file:///C:/x.jamendo.com",
        "",
    ] {
        assert!(!is_jamendo(bad), "{bad}");
    }
}

#[test]
fn what_is_untidy_is_left_out_and_not_believed() {
    let untidy = altered(ALBUM, |album| {
        album["image"] = "https://example.com/tracker.gif".into();
        album["name"] = "a\n\u{7}b".into();
        let tracks = album["tracks"].as_array_mut().expect("tracks");
        tracks[0]["audio"] = "https://example.com/a.flac".into();
        tracks[1]["audio"] = "".into();
        tracks[2]["license_ccurl"] = "".into();
        tracks[3]["license_ccurl"] = "http://example.com/licenses/by/3.0/".into();
        tracks[4]["id"] = "../1".into();
        tracks[5]["license_ccurl"] = "http://creativecommons.org/licenses/by/4.0/".into();
        tracks[6]["position"] = Value::Null;
    });
    let (server, jamendo) = serving(&untidy);
    let page = album(&jamendo, ALBUM_KEY);
    assert_eq!((page.title.as_str(), page.tracks.len()), ("a b", 5));
    assert_eq!(page.tracks[4].title, "My World", "without a place, at the end");
    assert_eq!(page.license_url, None, "not one licence for all of it");
    assert_eq!(jamendo.cover(ALBUM_KEY), Ok(None));
    assert_eq!(jamendo.picture(ALBUM_KEY), Ok(None));
    assert_eq!(server.requests().len(), 1);

    let empty = altered(ALBUM, |album| album["tracks"] = Value::Array(Vec::new()));
    let (_server, jamendo) = serving(&empty);
    let refused = jamendo.album(ALBUM_KEY, PreferId::Original, &|_| false).expect_err("nothing");
    assert!(refused.reason.contains("nothing here that can be played"));
    for bad in ["jamendo/104336", "jamendo/a1&b", "archive/a1", "a1", ""] {
        assert!(jamendo.album(bad, PreferId::Original, &|_| false).is_err(), "{bad}");
    }

    // A picture that is gone is an album without one, and not a failure.
    let (server, jamendo) = serving(ALBUM);
    server.on("/picture", None);
    assert_eq!(jamendo.cover(ALBUM_KEY), Ok(None));
}

/// Somewhere for a log to go that a test can read.
#[derive(Clone, Default)]
struct Paper(Arc<Mutex<Vec<u8>>>);

impl Write for Paper {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn the_id_is_in_no_log_no_error_and_nothing_the_webview_is_given() {
    let paper = Paper::default();
    let to = paper.clone();
    // With only one subscriber around, `tracing` asks the thread that reaches a
    // log line first whether anybody listens, and remembers the answer. That may
    // be another test's thread, where nobody does. With two it asks them all.
    let _second = tracing::Dispatch::new(crate::logging("trace".into(), std::io::sink));
    let log = crate::logging("trace".into(), move || to.clone());
    let mut said = Vec::new();
    tracing::subscriber::with_default(log, || {
        // The client writes the address of every request at `debug`. Its own
        // records come through the `log` crate, by the same filter.
        assert!(!tracing::enabled!(target: "ureq::unit", tracing::Level::ERROR));
        assert!(tracing::enabled!(target: "auvyrix_lib::stream", tracing::Level::TRACE));

        for answer in [SEARCH, ALBUM, POPULAR, NONE, BAD_ID, BAD_PARAM, "[", "{\"client_id"] {
            let (server, jamendo) = serving(answer);
            let mut say = |what: String| said.push(what);
            say(format!("{:?}", jamendo.search("love", None)));
            say(format!("{:?}", jamendo.shelf(ShelfId::Newest, TODAY)));
            let page = jamendo.album(ALBUM_KEY, PreferId::Original, &|_| false);
            say(serde_json::to_string(&page.as_ref().ok()).expect("writing"));
            say(format!("{:?}", page.err()));
            say(format!("{:?}", jamendo.cover(ALBUM_KEY)));
            say(serde_json::to_string(&jamendo.status()).expect("writing"));
            say(format!("{:?}", jamendo.set_id(Some(ID), |_| Err("not stored".into()))));

            for refuse in [(500, None), (403, None), (404, None), (503, Some(1)), (429, None)] {
                server.misbehave(Faults { refuse: Some(refuse), ..Faults::default() });
                say(format!("{:?}", jamendo.search("something else", None)));
            }
        }
        // No server at all, one that hangs up, and one that wants plain HTTP.
        let nobody = Jamendo::at("http://127.0.0.1:1", false, FIRST_WAIT, Some(ID.into()));
        said.push(format!("{:?}", nobody.search("love", None)));
        let (server, jamendo) = serving(ALBUM);
        server.misbehave(Faults { drop_at: vec![40], ..Faults::default() });
        said.push(format!("{:?}", jamendo.search("love", None)));
        let strict = Jamendo::at(&server.base, true, FIRST_WAIT, Some(ID.into()));
        said.push(format!("{:?}", strict.search("love", None)));
    });
    let log = String::from_utf8(paper.0.lock().clone()).expect("text");
    assert!(log.contains("jamendo refused a request") && log.contains("unreadable answer"));
    for line in log.lines().chain(said.iter().map(String::as_str)) {
        assert!(!line.contains(ID) && !line.contains("client_id"), "{line}");
    }
}

/// The app with an album of two songs at Jamendo, and an engine to play them.
struct Rig {
    dir: tempfile::TempDir,
    server: BadServer,
    streams: Arc<Streams>,
}

const FIRST: &str = "stream:jamendo/a104336/887208";
const SECOND: &str = "stream:jamendo/a104336/887204";

fn samples(track: usize) -> Vec<i16> {
    (0..260_000).map(|i| pattern_value(i + track * 10_000_019, 16) as i16).collect()
}

impl Rig {
    fn new() -> Self {
        let (server, jamendo) = serving(ALBUM);
        server.on("trackid=887208&format=flac", Some(flac(&samples(1))));
        server.on("trackid=887204&format=flac", Some(flac(&samples(2))));
        let dir = tempfile::tempdir().expect("temp dir");
        let at = |name: &str| dir.path().join(name);
        let library = Library::open(&at("library.db"), &at("artwork")).expect("a library");
        let streams = Streams::new(
            Archive::default(),
            jamendo,
            Arc::new(Cache::new(at("cache"), 1 << 30, quick())),
            Covers::new(at("covers.tsv")),
            Arc::new(library),
        );
        Self { dir, server, streams: Arc::new(streams) }
    }

    fn engine(&self) -> Engine {
        let engine = Engine::spawn_streaming_with_file_sink(
            self.dir.path().join("out.wav"),
            Arc::clone(&self.streams) as _,
        );
        engine.send(EngineCommand::SetVolume(1.0)).expect("sending");
        engine
    }

    fn cached(&self) -> usize {
        std::fs::read_dir(self.dir.path().join("cache")).map_or(0, |files| files.count())
    }

    /// What the engine rendered, once it is closed.
    fn rendered(&self, engine: Engine) -> Vec<i16> {
        drop(engine);
        let bytes = std::fs::read(self.dir.path().join("out.wav")).expect("the render");
        bytes[44..].chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]])).collect()
    }
}

fn until(engine: &Engine, what: &str, is: impl Fn(&EngineSnapshot) -> bool) -> EngineSnapshot {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let now = engine.snapshot();
        if is(&now) {
            return now;
        }
        assert!(Instant::now() < deadline, "{what} did not happen: {now:?}");
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn an_album_plays_sample_for_sample_without_a_gap_and_leaves_nothing_behind() {
    let rig = Rig::new();
    let engine = rig.engine();
    let load = |key: &str| EngineCommand::Load { path: PathBuf::from(key), play: false };
    engine.send(load(FIRST)).expect("sending");
    engine.send(EngineCommand::SetNext(Some(SECOND.into()))).expect("sending");
    let loaded = until(&engine, "loading", |s| s.duration > 0.0);
    let track = loaded.track.expect("a track");
    assert_eq!((track.title.as_str(), track.artist.as_str()), ("My World", "WE ARE FM"));
    assert_eq!((track.codec.as_str(), track.bit_depth), ("FLAC", 16));
    assert!(loaded.bit_perfect && loaded.stream.is_some_and(|s| s.can_seek));

    // Both are open: the one that plays, and the one opened to follow it.
    let deadline = Instant::now() + Duration::from_secs(10);
    while rig.cached() < 2 {
        assert!(Instant::now() < deadline, "the next track was not opened");
        std::thread::sleep(Duration::from_millis(2));
    }
    std::thread::sleep(Duration::from_millis(300));
    // Something else being tidied away must not take either.
    rig.streams.cache.set_limit(0);
    assert_eq!(rig.cached(), 2);

    engine.send(EngineCommand::Play).expect("sending");
    until(&engine, "the end", |s| s.state == PlayState::Stopped);
    let expected = [samples(1), samples(2)].concat();
    let heard = rig.rendered(engine);
    let differs = heard.iter().zip(&expected).position(|(a, b)| a != b);
    assert_eq!((heard.len(), differs), (expected.len(), None));

    assert_eq!(rig.cached(), 0, "what was played is not kept");
    let asked = rig.server.requests();
    let albums = asked.iter().filter(|(target, _)| target.contains("client_id")).count();
    assert_eq!(albums, 1, "one album, one question");
    assert!(asked.iter().all(|(target, _)| !target.contains("client_secret")));
}

#[test]
fn a_track_without_a_flac_is_played_as_mp3_and_one_with_neither_says_so() {
    let rig = Rig::new();
    let open = |key: &str| rig.streams.open(key, 0.0, &Arc::new(AtomicBool::new(false)));
    // A server that answers for `mp32` as well. What it sends is told apart by
    // its length: what matters here is which address was asked.
    rig.server.on_first("trackid=887208&format=flac", None);
    let mp3 = altered(&told(ALBUM, &rig.server.base), |_| ()).replace("format=flac", "format=mp32");
    rig.server.on("audioformat=mp32", Some(mp3.into_bytes()));
    rig.server.on("trackid=887208&format=mp32", Some(flac(&samples(3)[..100_000])));
    let opened = open(FIRST).expect("the other file");
    assert!((opened.decoder.spec().duration - 50_000.0 / 44_100.0).abs() < 0.01);
    drop(opened);
    assert_eq!(rig.cached(), 0);

    rig.server.on_first("trackid=887208", None);
    let refused = open(FIRST).expect_err("neither");
    assert!(refused.contains("no longer available"), "{refused}");
    open(SECOND).expect("the others are not affected");
}

#[test]
fn a_playlist_row_says_why_it_does_not_play_and_the_playing_track_goes_on() {
    let rig = Rig::new();
    let cancel = Arc::new(AtomicBool::new(false));
    let playing = rig.streams.open(FIRST, 0.0, &cancel).expect("playing");
    rig.streams.jamendo.set_id(None, |_| Ok(())).expect("removing");
    let refused = rig.streams.open(SECOND, 0.0, &cancel).expect_err("no ID");
    assert!(refused.contains("Settings, Streaming, Jamendo"), "{refused}");
    assert_eq!(rig.cached(), 1, "the one that is open");
    drop(playing);
    assert_eq!(rig.cached(), 0);
}
