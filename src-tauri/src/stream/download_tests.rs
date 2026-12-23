//! Saving, from a server that misbehaves to a file in the library folder.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use sha1::{Digest, Sha1};

use super::archive::{Archive, SaveAs};
use super::convert::Convert;
use super::covers::Covers;
use super::download::{Download, DownloadState, Downloads};
use super::jamendo::Jamendo;
use super::opener::{StreamOpener, Streams};
use super::testing::{flac, quick, BadServer, Faults};
use super::transfer::Cache;
use super::{saved, PreferId, Source};
use crate::audio::decoder::{pattern_value, write_pattern_wav, DecodedBlock, Decoder};
use crate::library::{tags, Library};

const ALBUM: &str = "archive/show";
const PATIENCE: Duration = Duration::from_secs(20);

fn samples(seed: usize) -> Vec<i16> {
    (0..120_000).map(|i| pattern_value(i + seed * 1_000_000, 16) as i16).collect()
}

fn key(name: &str) -> String {
    format!("stream:archive/show/{name}")
}

fn sha1(bytes: &[u8]) -> String {
    Sha1::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// One song as the Archive describes it.
fn described(name: &str, title: &str, track: &str, body: &[u8]) -> Value {
    json!({
        "name": name, "source": "original", "format": "Flac", "size": body.len().to_string(),
        "length": "1.36", "title": title, "creator": "The Band", "album": "Live There",
        "track": track, "sha1": sha1(body),
    })
}

struct Rig {
    dir: tempfile::TempDir,
    server: BadServer,
}

/// One run of the app.
struct App {
    streams: Arc<Streams>,
    downloads: Arc<Downloads>,
}

impl Rig {
    /// A concert of two songs, `a.flac` and `b.flac`.
    fn new() -> Self {
        let rig = Self {
            dir: tempfile::tempdir().expect("temp dir"),
            server: BadServer::serving(b"nothing here".to_vec()),
        };
        let (a, b) = (flac(&samples(1)), flac(&samples(2)));
        rig.describe(json!([
            described("a.flac", "First", "01", &a),
            described("b.flac", "Second", "02", &b),
        ]));
        rig.server.also("/download/show/a.flac", a);
        rig.server.also("/download/show/b.flac", b);
        rig
    }

    fn describe(&self, files: Value) {
        let about = json!({
            "identifier": "show", "mediatype": "etree", "collection": ["TheBand", "etree"],
            "title": "The Band Live There on 1999-05-01", "creator": "The Band",
            "date": "1999-05-01", "source": "SBD", "lineage": "DAT > FLAC",
        });
        let answer = json!({ "metadata": about, "files": files });
        self.server.also("/metadata/show", serde_json::to_vec(&answer).expect("writing"));
    }

    /// Start the app over what an earlier run left.
    fn app(&self) -> App {
        let dir = self.dir.path();
        let library = Library::open(&dir.join("library.db"), &dir.join("artwork"));
        let cache = Cache::new(dir.join("cache"), 1 << 30, quick());
        let streams = Arc::new(Streams::new(
            Archive::at(&self.server.base, false),
            Jamendo::new(None),
            Arc::new(cache),
            Covers::new(dir.join("covers.tsv")),
            Arc::new(library.expect("a library")),
        ));
        let folder = self.folder();
        let rest = (Duration::from_millis(50), Duration::from_millis(200));
        let downloads =
            Arc::new(Downloads::resting(Arc::clone(&streams), move || Some(folder.clone()), rest));
        downloads.start(|_| {});
        App { streams, downloads }
    }

    fn folder(&self) -> PathBuf {
        self.dir.path().join("Music")
    }

    /// Every file under the download folder, as paths inside it.
    fn files(&self) -> Vec<String> {
        fn walk(dir: &Path, root: &Path, out: &mut Vec<String>) {
            for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    walk(&path, root, out);
                } else {
                    let inside = path.strip_prefix(root).expect("inside the folder");
                    out.push(inside.to_string_lossy().replace('\\', "/"));
                }
            }
        }
        let mut out = Vec::new();
        walk(&self.folder(), &self.folder(), &mut out);
        out.sort();
        out
    }

    /// First bytes asked for of one file.
    fn asked(&self, name: &str) -> Vec<u64> {
        let target = format!("/download/show/{name}");
        self.server.requests().into_iter().filter(|r| r.0 == target).map(|r| r.1).collect()
    }
}

impl App {
    fn save_all(&self) {
        self.downloads.add(ALBUM, SaveAs::default(), None, None).expect("adding the album");
    }

    fn wait(&self, what: &str, done: impl Fn(&[Download]) -> bool) -> Vec<Download> {
        let deadline = Instant::now() + PATIENCE;
        loop {
            let list = self.downloads.list();
            if done(&list) {
                return list;
            }
            assert!(Instant::now() < deadline, "{what} never happened: {list:#?}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn wait_all(&self, state: DownloadState) -> Vec<Download> {
        self.wait(&format!("{state:?}"), |list| list.iter().all(|row| row.state == state))
    }

    /// Wait until some of both songs is here.
    fn wait_bytes(&self) {
        let deadline = Instant::now() + PATIENCE;
        let started = |app: &Self| {
            app.downloads.state().moving.iter().filter(|moving| moving.done_bytes > 0).count()
        };
        while started(self) < 2 {
            assert!(Instant::now() < deadline, "nothing arrived");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Close it the way `lib.rs` does.
    fn close(self) {
        self.downloads.stop();
        self.streams.cache.close_all();
    }
}

fn decoded(decoder: &mut Decoder) -> Vec<i64> {
    let mut out = Vec::new();
    while let Some(block) = decoder.next_block().expect("decoding") {
        let DecodedBlock::Integer(block) = block else { panic!("a FLAC decodes to integers") };
        out.extend(block.iter().map(|sample| i64::from(sample >> 16)));
    }
    out
}

const TWO: [&str; 2] = ["The Band/Live There/01 First.flac", "The Band/Live There/02 Second.flac"];

#[test]
fn an_album_saved_while_it_plays_is_fetched_once() {
    let rig = Rig::new();
    let app = rig.app();
    // The network goes quiet part way through, so that both are at it at once.
    rig.server.misbehave(Faults { silent_from: Some(200_000), ..Faults::default() });
    let cancel = Arc::new(AtomicBool::new(false));
    let mut playing = app.streams.open(&key("a.flac"), 0.0, &cancel).expect("playing");
    app.save_all();
    app.wait_bytes();
    rig.server.misbehave(Faults::default());

    let list = app.wait_all(DownloadState::Done);
    assert_eq!(list.len(), 2);
    assert_eq!(rig.files(), TWO);
    for (name, row) in ["a.flac", "b.flac"].into_iter().zip(&list) {
        let sent = rig.server.sent(&format!("/download/show/{name}"));
        assert_eq!(sent, row.size_bytes, "{name}: every byte once");
    }

    // The listener was not disturbed, and what was saved is the same music.
    let expected: Vec<i64> = samples(1).into_iter().map(i64::from).collect();
    assert_eq!(decoded(&mut playing.decoder), expected);
    let path = PathBuf::from(list[0].path.as_ref().expect("a path"));
    let mut saved = Decoder::open(&path).expect("the saved file");
    assert_eq!(decoded(&mut saved), expected);

    let tags = tags::read(&path);
    assert_eq!(tags.title.as_deref(), Some("First"));
    assert_eq!(tags.artist.as_deref(), Some("The Band"));
    assert_eq!(tags.album_artist.as_deref(), Some("The Band"));
    assert_eq!(tags.album.as_deref(), Some("Live There"));
    assert_eq!((tags.track_no, tags.track_total, tags.year), (Some(1), Some(2), Some(1999)));
    let comment = tags.comment.expect("a comment");
    assert!(comment.contains("https://archive.org/details/show"), "{comment}");
    assert!(comment.contains("DAT > FLAC"), "{comment}");
}

/// A FLAC as an uploader would have tagged it.
fn tagged_flac(dir: &Path, samples: &[i16]) -> Vec<u8> {
    use lofty::config::WriteOptions;
    use lofty::prelude::*;
    use lofty::tag::{ItemKey, Tag, TagType};

    let path = dir.join("tagged.flac");
    std::fs::write(&path, flac(samples)).expect("writing");
    let mut tag = Tag::new(TagType::VorbisComments);
    for (key, value) in [
        (ItemKey::Genre, "Free Jazz"),
        (ItemKey::ReplayGainTrackGain, "-7.25 dB"),
        (ItemKey::EncoderSoftware, "reference libFLAC"),
    ] {
        assert!(tag.insert_text(key, value.to_string()));
    }
    tag.save_to_path(&path, WriteOptions::default()).expect("tagging");
    std::fs::read(&path).expect("reading")
}

#[test]
fn an_album_is_converted_while_it_is_saved() {
    let rig = Rig::new();
    let body = tagged_flac(rig.dir.path(), &samples(1));
    rig.describe(json!([
        described("a.flac", "First", "01", &body),
        described("b.mp3", "Second", "02", b"an MP3 that is not one"),
    ]));
    rig.server.also("/download/show/a.flac", body);
    rig.server.also("/download/show/b.mp3", b"an MP3 that is not one".to_vec());
    let app = rig.app();
    let alac = SaveAs { format: None, convert: Some(Convert::Alac) };
    app.downloads.add(ALBUM, alac, None, None).expect("adding");
    let list = app.wait_all(DownloadState::Done);
    let converts: Vec<_> = list.iter().map(|row| row.convert).collect();
    assert_eq!(converts, [Some(Convert::Alac), None], "what is lossy stays what it is");
    let names = ["The Band/Live There/01 First.m4a", "The Band/Live There/02 Second.mp3"];
    assert_eq!(rig.files(), names, "and nothing is left behind");

    let path = PathBuf::from(list[0].path.as_ref().expect("a path"));
    assert_eq!(list[0].size_bytes, path.metadata().expect("the file").len());
    assert_eq!(list[0].reason, None);
    let mut saved = Decoder::open(&path).expect("the saved file");
    assert_eq!((saved.spec().codec.as_str(), saved.spec().bit_depth), ("alac", 16));
    let expected: Vec<i64> = samples(1).into_iter().map(i64::from).collect();
    assert_eq!(decoded(&mut saved), expected, "the samples of the source, after tagging");

    let tags = tags::read(&path);
    assert_eq!(tags.title.as_deref(), Some("First"));
    assert_eq!(tags.album_artist.as_deref(), Some("The Band"));
    assert_eq!((tags.track_no, tags.track_total, tags.year), (Some(1), Some(2), Some(1999)));
    assert_eq!(tags.genre.as_deref(), Some("Free Jazz"), "what the uploader wrote");
    assert_eq!(tags.replay_gain.track_gain_db, Some(-7.25));
    assert!(tags.comment.expect("a comment").contains("https://archive.org/details/show"));

    // The page shows the file there is, and the key plays it.
    let page = app.streams.album(ALBUM, PreferId::Original).expect("the album");
    assert_eq!((page.tracks[0].format.as_str(), page.tracks[0].saved), ("M4A", true));
    let cancel = Arc::new(AtomicBool::new(false));
    let opened = app.streams.open(&key("a.flac"), 0.0, &cancel).expect("playing");
    assert_eq!(opened.decoder.spec().codec, "alac");
    app.close();

    // What it was converted to is part of the list.
    assert_eq!(rig.app().downloads.list()[0].convert, Some(Convert::Alac));
}

#[test]
fn what_cannot_be_converted_is_saved_as_it_is() {
    let rig = Rig::new();
    // Four channels, which no format here is made with.
    let wav = rig.dir.path().join("four.wav");
    write_pattern_wav(&wav, 44_100, 4, 16, 5_000);
    let body = std::fs::read(&wav).expect("reading");
    rig.describe(json!([described("a.wav", "First", "01", &body)]));
    rig.server.also("/download/show/a.wav", body);
    let app = rig.app();
    let alac = SaveAs { format: None, convert: Some(Convert::Alac) };
    app.downloads.add(ALBUM, alac, None, None).expect("adding");
    let list = app.wait_all(DownloadState::Done);
    assert_eq!(rig.files(), ["The Band/Live There/01 First.wav"]);
    let said = list[0].reason.as_deref();
    assert_eq!(said, Some("Could not be converted. Saved as WAV"));
}

#[test]
fn a_saved_track_plays_from_its_file_and_from_the_source_once_that_is_gone() {
    let rig = Rig::new();
    let app = rig.app();
    app.save_all();
    let list = app.wait_all(DownloadState::Done);

    rig.server.misbehave(Faults { refuse: Some((503, None)), ..Faults::default() });
    let cancel = Arc::new(AtomicBool::new(false));
    let opened = app.streams.open(&key("a.flac"), 0.5, &cancel).expect("offline");
    assert!(opened.decoder.feed().is_none(), "a file, not a stream");
    assert!((opened.position - 0.5).abs() < 0.2, "{}", opened.position);
    // Both before it is open and after: the engine asks for the first, and would
    // otherwise make a title out of the key for the second.
    let known = app.streams.known_labels(&key("a.flac"));
    for labels in [known.as_ref(), opened.decoder.labels()] {
        let labels = labels.expect("labels");
        assert_eq!((labels.title.as_str(), labels.artist.as_str()), ("First", "The Band"));
    }
    assert!(saved::has_album(&app.streams.library, ALBUM));

    // Nothing to do for what is there, and work again for what was deleted.
    rig.server.misbehave(Faults::default());
    assert_eq!(app.downloads.add(ALBUM, SaveAs::default(), None, None).expect("adding").added, 0);
    std::fs::remove_file(list[0].path.as_ref().expect("a path")).expect("deleting");
    let opened = app.streams.open(&key("a.flac"), 0.0, &cancel).expect("from the source");
    assert!(opened.decoder.feed().is_some());
    let again = app.downloads.add(ALBUM, SaveAs::default(), None, None).expect("adding");
    assert_eq!((again.added, again.skipped), (1, 1));
    app.wait_all(DownloadState::Done);
    assert_eq!(rig.files(), TWO);
}

#[test]
fn a_damaged_file_is_fetched_again_once() {
    let rig = Rig::new();
    let good = flac(&samples(1));
    let mut bad = good.clone();
    let middle = bad.len() / 2;
    bad[middle] ^= 1;
    rig.server.also("/download/show/a.flac", bad);
    let app = rig.app();
    let only = [key("a.flac")];
    app.downloads.add(ALBUM, SaveAs::default(), Some(&only), None).expect("adding");
    let failed = app.wait_all(DownloadState::Failed);
    assert_eq!(failed.len(), 1, "only the track that was asked for");
    assert!(failed[0].reason.as_ref().is_some_and(|r| r.contains("damaged")), "{failed:?}");
    assert_eq!(rig.files(), Vec::<String>::new(), "nothing damaged is left behind");
    assert_eq!(rig.asked("a.flac").iter().filter(|at| **at == 0).count(), 2);

    rig.server.also("/download/show/a.flac", good);
    app.downloads.resume(None);
    app.wait_all(DownloadState::Done);
    assert_eq!(rig.files(), TWO[..1]);
}

#[test]
fn a_download_survives_a_pause_and_a_restart_without_starting_over() {
    let rig = Rig::new();
    rig.server.misbehave(Faults { silent_from: Some(200_000), ..Faults::default() });
    let app = rig.app();
    app.save_all();
    app.wait_bytes();
    app.downloads.pause(None);
    app.wait_all(DownloadState::Paused);
    app.close();

    // Still paused, and nothing is sent.
    rig.server.misbehave(Faults::default());
    let before = rig.server.requests().len();
    let app = rig.app();
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(app.wait_all(DownloadState::Paused).len(), 2);
    assert_eq!(rig.server.requests().len(), before);

    app.downloads.resume(None);
    app.wait_all(DownloadState::Done);
    assert_eq!(rig.files(), TWO);
    for name in ["a.flac", "b.flac"] {
        assert_eq!(rig.asked(name).iter().filter(|at| **at == 0).count(), 1, "{name}");
    }
}

#[test]
fn what_was_running_when_the_app_closed_carries_on_by_itself() {
    let rig = Rig::new();
    rig.server.misbehave(Faults { silent_from: Some(200_000), ..Faults::default() });
    let app = rig.app();
    app.save_all();
    app.wait_bytes();
    app.close();
    rig.server.misbehave(Faults::default());
    let app = rig.app();
    app.wait_all(DownloadState::Done);
    assert_eq!(rig.files(), TWO);
}

#[test]
fn a_lost_connection_is_waited_out() {
    let rig = Rig::new();
    let app = rig.app();
    app.save_all();
    app.wait_all(DownloadState::Done);
    app.downloads.clear_done();
    assert!(app.downloads.list().is_empty());
    std::fs::remove_dir_all(rig.folder()).expect("deleting what was saved");

    app.streams.archive.forget("show");
    app.save_all();
    rig.server.misbehave(Faults { refuse: Some((500, None)), ..Faults::default() });
    let deadline = Instant::now() + PATIENCE;
    while app.downloads.state().held.is_none() {
        let done = app.downloads.list().iter().all(|row| row.state == DownloadState::Done);
        assert!(Instant::now() < deadline && !done, "{:?}", app.downloads.list());
        std::thread::sleep(Duration::from_millis(1));
    }
    let list = app.downloads.list();
    assert!(list.iter().all(|row| row.state != DownloadState::Failed), "{list:?}");
    rig.server.misbehave(Faults::default());
    app.wait_all(DownloadState::Done);
    assert_eq!(rig.files(), TWO);
}

#[test]
fn removing_a_download_leaves_nothing_and_removing_a_saved_one_leaves_the_file() {
    let rig = Rig::new();
    rig.server.misbehave(Faults { silent_from: Some(200_000), ..Faults::default() });
    let app = rig.app();
    app.save_all();
    app.wait_bytes();
    let ids: Vec<i64> = app.downloads.list().iter().map(|row| row.id).collect();
    app.downloads.remove(&ids);
    app.wait("stopping", |_| app.downloads.state().moving.is_empty());
    assert_eq!(rig.files(), Vec::<String>::new());

    rig.server.misbehave(Faults::default());
    app.save_all();
    let list = app.wait_all(DownloadState::Done);
    app.downloads.remove(&[list[0].id]);
    assert_eq!(app.downloads.list().len(), 1);
    assert_eq!(rig.files(), TWO);
}

#[test]
fn a_file_that_is_already_there_is_not_written_over() {
    let rig = Rig::new();
    let mine = rig.folder().join(TWO[0]);
    std::fs::create_dir_all(mine.parent().expect("a folder")).expect("the folder");
    std::fs::write(&mine, b"mine").expect("writing");
    let app = rig.app();
    app.save_all();
    app.wait_all(DownloadState::Done);
    assert_eq!(std::fs::read(&mine).expect("still there"), b"mine");
    assert_eq!(rig.files(), ["The Band/Live There/01 First (2).flac", TWO[0], TWO[1]]);
}

#[test]
fn names_from_the_source_stay_in_the_folder() {
    let rig = Rig::new();
    let song = flac(&samples(3));
    let mut hostile = described("a.flac", "..\\..\\..\\evil", "01", &song);
    hostile["album"] = json!("../../CON");
    hostile["creator"] = json!("C:\\Windows");
    rig.describe(json!([hostile]));
    rig.server.also("/download/show/a.flac", song);
    let app = rig.app();
    app.save_all();
    let list = app.wait_all(DownloadState::Done);
    assert_eq!(rig.files().len(), 1);
    let path = PathBuf::from(list[0].path.as_ref().expect("a path"));
    assert!(path.starts_with(rig.folder()) && path.is_file(), "{path:?}");
    assert!(!path.components().any(|part| part.as_os_str() == ".."), "{path:?}");
}

#[test]
fn a_file_without_room_for_tags_or_checksum_is_still_saved() {
    let rig = Rig::new();
    // Not audio at all, and nothing said about its checksum.
    let body = vec![7u8; 50_000];
    let mut plain = described("a.flac", "First", "01", &body);
    plain.as_object_mut().expect("an object").remove("sha1");
    rig.describe(json!([plain]));
    rig.server.also("/download/show/a.flac", body.clone());
    let app = rig.app();
    app.save_all();
    app.wait_all(DownloadState::Done);
    assert_eq!(std::fs::read(rig.folder().join(TWO[0])).expect("the file"), body);
}

#[test]
fn the_album_page_shows_what_is_saved() {
    let rig = Rig::new();
    let app = rig.app();
    let only = [key("b.flac")];
    let flac = SaveAs { format: Some("flac"), convert: None };
    app.downloads.add(ALBUM, flac, Some(&only), None).expect("adding");
    app.wait_all(DownloadState::Done);
    let is_saved = |key: &str| saved::file_of(&app.streams.library, key).is_some();
    let album = app.streams.archive.album(ALBUM, PreferId::Original, &is_saved).expect("the album");
    let marks: Vec<bool> = album.tracks.iter().map(|track| track.saved).collect();
    assert_eq!(marks, [false, true]);
    assert_eq!(rig.files(), TWO[1..]);
}

#[test]
fn what_jamendo_plays_is_not_saved() {
    let app = Rig::new().app();
    let refused = app.downloads.add("jamendo/a1", SaveAs::default(), None, None);
    assert!(refused.is_err_and(|reason| reason.contains("not saved")));
    assert!(app.downloads.list().is_empty());
}
