//! The engine, fed from a network that misbehaves.
//!
//! Rendered through the file sink like the null and gapless tests, so what is
//! compared is the audio and not a claim about it.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::opener::{open_asset, Opened, StreamOpener};
use super::testing::{flac, quick, BadServer, Faults};
use super::transfer::{Cache, Options};
use super::{RemoteAsset, TrackLabels};
use crate::audio::decoder::pattern_value;
use crate::audio::dsp::DspConfig;
use crate::audio::engine::{Engine, EngineCommand, EngineSnapshot, PlayState};

/// How long a transport command may take while the network is silent.
const PROMPT: Duration = Duration::from_millis(250);

/// One server per track, behind keys the engine takes for real ones.
struct Tracks {
    cache: Arc<Cache>,
    urls: Vec<(String, String)>,
}

impl StreamOpener for Tracks {
    fn open(&self, key: &str, start_at: f64, cancel: &Arc<AtomicBool>) -> Result<Opened, String> {
        let url = self.urls.iter().find(|(k, _)| k == key).map(|(_, url)| url.clone());
        let asset = RemoteAsset {
            url: url.ok_or("no such track")?,
            extension: "flac".into(),
            labels: TrackLabels { title: format!("Title of {key}"), ..TrackLabels::default() },
            duration: 0.0,
            bitrate_kbps: 0,
            keep: true,
        };
        Ok(open_asset(&self.cache, key, &asset, start_at, cancel)?)
    }
}

struct Rig {
    dir: tempfile::TempDir,
    servers: Vec<BadServer>,
    engine: Option<Engine>,
}

fn key(index: usize) -> PathBuf {
    PathBuf::from(format!("stream:archive/test/{index}.flac"))
}

/// Stereo samples that differ between tracks and never repeat within one.
fn samples(track: usize, seconds: f64) -> Vec<i16> {
    let count = (seconds * 44_100.0) as usize * 2;
    (0..count).map(|i| pattern_value(i + track * 10_000_019, 16) as i16).collect()
}

fn rig(tracks: &[Vec<i16>]) -> Rig {
    rig_with(tracks, quick())
}

fn rig_with(tracks: &[Vec<i16>], options: Options) -> Rig {
    let dir = tempfile::tempdir().expect("temp dir");
    let servers: Vec<BadServer> = tracks.iter().map(|t| BadServer::serving(flac(t))).collect();
    let urls = servers
        .iter()
        .enumerate()
        .map(|(i, s)| (key(i).display().to_string(), format!("{}/{i}.flac", s.base)));
    let cache = Arc::new(Cache::new(dir.path().join("cache"), 1 << 30, options));
    let streams = Arc::new(Tracks { cache, urls: urls.collect() });
    let engine = Engine::spawn_streaming_with_file_sink(dir.path().join("out.wav"), streams);
    engine.send(EngineCommand::SetVolume(1.0)).expect("sending");
    Rig { dir, servers, engine: Some(engine) }
}

impl Rig {
    fn send(&self, command: EngineCommand) {
        self.engine.as_ref().expect("running").send(command).expect("sending");
    }

    fn play(&self, index: usize) {
        self.send(EngineCommand::Load { path: key(index), play: true });
    }

    fn now(&self) -> EngineSnapshot {
        self.engine.as_ref().expect("running").snapshot()
    }

    fn until(
        &self,
        what: &str,
        within: Duration,
        is: impl Fn(&EngineSnapshot) -> bool,
    ) -> EngineSnapshot {
        let deadline = Instant::now() + within;
        loop {
            let now = self.now();
            if is(&now) {
                return now;
            }
            assert!(Instant::now() < deadline, "{what} did not happen in {within:?}: {now:?}");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// Load a track paused with another behind it, and wait until both are
    /// open. A render is unpaced, and would otherwise be over before the
    /// second track had been asked for.
    fn line_up(&self, first: usize, second: usize) {
        self.send(EngineCommand::Load { path: key(first), play: false });
        self.send(EngineCommand::SetNext(Some(key(second))));
        self.until("loading", Duration::from_secs(5), |s| s.duration > 0.0);
        std::thread::sleep(Duration::from_millis(400));
    }

    /// Play what is loaded and paused to its end.
    fn play_out(&mut self) -> Vec<i16> {
        self.send(EngineCommand::Play);
        self.finish()
    }

    fn finish(&mut self) -> Vec<i16> {
        self.until("the end", Duration::from_secs(30), |s| s.state == PlayState::Stopped);
        self.rendered()
    }

    /// Close the engine and read what it played.
    fn rendered(&mut self) -> Vec<i16> {
        self.engine = None;
        read(&self.dir.path().join("out.wav"))
    }
}

fn read(wav: &Path) -> Vec<i16> {
    let bytes = std::fs::read(wav).expect("the render");
    bytes[44..].chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]])).collect()
}

#[track_caller]
fn assert_same(rendered: &[i16], expected: &[i16]) {
    let differs = rendered.iter().zip(expected).position(|(a, b)| a != b);
    assert_eq!(
        (rendered.len(), differs),
        (expected.len(), None),
        "length and first differing sample"
    );
}

#[test]
fn a_stream_renders_the_same_samples_as_the_file() {
    let source = samples(0, 6.0);
    let mut rig = rig(std::slice::from_ref(&source));
    // Three breaks, one of them inside the first header read.
    let drop_at = vec![20, 333_333, 700_001];
    rig.servers[0].misbehave(Faults { drop_at, ..Faults::default() });
    rig.send(EngineCommand::Load { path: key(0), play: false });
    let loaded = rig.until("loading", Duration::from_secs(5), |s| s.duration > 0.0);
    let track = loaded.track.expect("a track");
    assert_eq!((track.codec.as_str(), track.bit_depth, track.sample_rate), ("FLAC", 16, 44_100));
    assert!(track.title.starts_with("Title of"), "a stream brings its own title");
    assert!(track.bitrate_kbps > 0, "read from the file's own header");
    assert!(loaded.stream.is_some_and(|s| s.can_seek && s.failure.is_none()));
    assert!(loaded.bit_perfect, "where the bytes came from is not a condition");
    let streamed = rig.play_out();

    let file = rig.dir.path().join("same.flac");
    std::fs::write(&file, flac(&source)).expect("writing the file");
    rig.engine = Some(Engine::spawn_with_file_sink(rig.dir.path().join("out.wav")));
    rig.send(EngineCommand::SetVolume(1.0));
    rig.send(EngineCommand::Load { path: file, play: false });
    let loaded = rig.until("loading", Duration::from_secs(5), |s| s.duration > 0.0);
    assert_eq!(loaded.stream, None);
    assert_same(&rig.play_out(), &source);
    assert_same(&streamed, &source);
}

#[test]
fn pause_and_stop_answer_while_the_connection_is_silent() {
    // Silent before the first byte, and silent in the middle of the track.
    for wall in [0, 900_000] {
        // Patient enough that giving up cannot be mistaken for answering.
        let patient = Options { give_up: Duration::from_secs(20), ..quick() };
        let rig = rig_with(&[samples(0, 20.0)], patient);
        rig.servers[0].misbehave(Faults { silent_from: Some(wall), ..Faults::default() });
        rig.play(0);
        rig.until("a stall", Duration::from_secs(5), |s| {
            s.state == PlayState::Buffering && (wall == 0 || s.position > 1.0)
        });
        rig.send(EngineCommand::Pause);
        rig.until("pause", PROMPT, |s| s.state == PlayState::Paused);
        rig.send(EngineCommand::Play);
        rig.until("play", PROMPT, |s| s.state == PlayState::Buffering);
        rig.send(EngineCommand::Seek(15.0));
        rig.send(EngineCommand::Seek(16.0));
        rig.send(EngineCommand::Pause);
        rig.until("pause during a seek", PROMPT, |s| s.state == PlayState::Paused);
        rig.send(EngineCommand::SetVolume(0.5));
        rig.until("volume", PROMPT, |s| s.volume == 0.5);
        rig.send(EngineCommand::Stop);
        let stopped = rig.until("stop", PROMPT, |s| s.state == PlayState::Stopped);
        assert!(stopped.track.is_none() && stopped.stream.is_none());
        // And nothing that was still on its way brings it back.
        std::thread::sleep(Duration::from_millis(500));
        assert_eq!(rig.now(), stopped);
    }
}

#[test]
fn a_stall_loses_nothing_and_adds_nothing() {
    let source = samples(0, 8.0);
    let mut rig = rig(std::slice::from_ref(&source));
    rig.servers[0].misbehave(Faults { silent_from: Some(900_000), ..Faults::default() });
    rig.play(0);
    rig.until("a stall", Duration::from_secs(5), |s| {
        s.state == PlayState::Buffering && s.position > 2.0
    });
    rig.servers[0].misbehave(Faults::default());
    assert_same(&rig.finish(), &source);
}

#[test]
fn seeking_near_the_end_stays_in_the_stream_being_heard() {
    let tracks = [samples(0, 2.0), samples(1, 1.0)];
    let mut rig = rig(&tracks);
    rig.line_up(0, 1);
    for to in [1.7, 0.5] {
        rig.send(EngineCommand::Seek(to));
        let there =
            rig.until("the seek", Duration::from_secs(5), |s| (s.position - to).abs() < 0.15);
        assert_eq!(there.track.map(|t| t.path), Some(key(0).display().to_string()));
    }
    // The next stream is opened again; as in `line_up`, a render would not wait.
    std::thread::sleep(Duration::from_millis(400));
    let rendered = rig.play_out();
    let whole = tracks.concat();
    let skipped = whole.len() - rendered.len();
    assert!(skipped.abs_diff(44_100) < 13_230, "from about half a second in: {skipped}");
    assert_same(&rendered, &whole[skipped..]);
}

#[test]
fn seeking_past_what_has_arrived_plays_from_there_and_back_again() {
    let source = samples(0, 40.0);
    let mut rig = rig(std::slice::from_ref(&source));
    rig.send(EngineCommand::Load { path: key(0), play: false });
    rig.until("loading", Duration::from_secs(5), |s| s.duration > 39.0);
    let sent = |rig: &Rig| rig.servers[0].requests().iter().map(|r| r.1).max().unwrap_or(0);
    assert!(sent(&rig) < 3_000_000, "the far end has already been fetched");

    rig.send(EngineCommand::Seek(35.0));
    rig.until("the jump", Duration::from_secs(5), |s| {
        s.position > 34.8 && s.position < 35.1 && s.state == PlayState::Paused
    });
    // The bar shows where it was dropped before the engine has got there.
    let deadline = Instant::now() + Duration::from_secs(5);
    while sent(&rig) < 5_000_000 {
        assert!(Instant::now() < deadline, "the jump never asked for the far end");
        std::thread::sleep(Duration::from_millis(2));
    }

    rig.send(EngineCommand::Seek(5.0));
    rig.until("the way back", Duration::from_secs(5), |s| s.position > 4.8 && s.position < 5.1);
    rig.send(EngineCommand::Seek(36.0));
    rig.until("the last jump", Duration::from_secs(5), |s| s.position > 35.8 && s.position < 36.1);
    // The samples never repeat, so ending the same way means every sample
    // from the landing point on is there, once, in order.
    let rendered = rig.play_out();
    assert!(source.ends_with(&rendered));
    let from = (source.len() - rendered.len()) as f64 / 2.0 / 44_100.0;
    assert!((35.8..=36.0).contains(&from), "landed at {from}");
}

#[test]
fn a_lost_connection_stops_with_a_reason_and_play_carries_on_from_there() {
    let source = samples(0, 10.0);
    let mut rig = rig(std::slice::from_ref(&source));
    rig.servers[0].misbehave(Faults { silent_from: Some(900_000), ..Faults::default() });
    rig.play(0);
    let failed = rig.until("giving up", Duration::from_secs(10), |s| {
        s.stream.as_ref().is_some_and(|stream| stream.failure.is_some())
    });
    assert_eq!(failed.state, PlayState::Stopped);
    assert_eq!(failed.track.as_ref().map(|t| t.path.clone()), Some(key(0).display().to_string()));
    // The queue moves on when a track ends, and this one did not.
    let before = EngineSnapshot { state: PlayState::Playing, ..failed.clone() };
    assert!(!crate::track_ended(&before, &failed));
    assert!(crate::track_ended(&before, &EngineSnapshot { stream: None, ..failed.clone() }));
    assert!(failed.position > 3.0, "what had arrived was played first: {}", failed.position);

    rig.servers[0].misbehave(Faults::default());
    rig.send(EngineCommand::TogglePlay);
    // By the state, which changes last. The reason is cleared a moment earlier,
    // and `finish` would take what is still `Stopped` then for the end.
    rig.until("another go", Duration::from_secs(5), |s| s.state != PlayState::Stopped);
    assert!(rig.now().stream.is_none_or(|stream| stream.failure.is_none()));
    let rendered = rig.finish();
    assert!(source.ends_with(&rendered) && !rendered.is_empty());
    let from = (source.len() - rendered.len()) as f64 / 2.0 / 44_100.0;
    assert!((from - failed.position).abs() < 0.2, "{from} is not where it failed");
}

#[test]
fn a_track_that_cannot_open_fails_without_becoming_a_finished_one() {
    let rig = rig(&[samples(0, 1.0)]);
    rig.servers[0].misbehave(Faults { refuse: Some((404, None)), ..Faults::default() });
    rig.play(0);
    let failed = rig.until("failing", Duration::from_secs(5), |s| {
        s.stream.as_ref().is_some_and(|stream| stream.failure.is_some())
    });
    assert_eq!(failed.state, PlayState::Stopped);
    assert!(failed.stream.and_then(|s| s.failure).unwrap().contains("no longer available"));
}

#[test]
fn two_streams_join_without_a_gap() {
    let tracks = [samples(0, 3.0), samples(1, 3.0)];
    let mut rig = rig(&tracks);
    rig.line_up(0, 1);
    assert_same(&rig.play_out(), &tracks.concat());
}

#[test]
fn a_next_stream_that_is_not_open_in_time_is_waited_for() {
    let tracks = [samples(0, 3.0), samples(1, 3.0)];
    let mut rig = rig(&tracks);
    rig.servers[1].misbehave(Faults { silent_from: Some(0), ..Faults::default() });
    rig.line_up(0, 1);
    rig.send(EngineCommand::Play);
    let shown = key(1).display().to_string();
    rig.until("the second", Duration::from_secs(5), |s| {
        s.track.as_ref().is_some_and(|t| t.path == shown) && s.state == PlayState::Buffering
    });
    rig.servers[1].misbehave(Faults::default());
    // Loaded afresh, which starts the render over.
    assert_same(&rig.finish(), &tracks[1]);
}

#[test]
fn a_stream_loops_onto_itself() {
    let source = samples(0, 3.0);
    let mut rig = rig(std::slice::from_ref(&source));
    rig.line_up(0, 0);
    assert_same(&rig.play_out(), &[source.clone(), source].concat());
    let from_the_top = rig.servers[0].requests().iter().filter(|r| r.1 == 0).count();
    assert_eq!(from_the_top, 1, "the second time round is from the cache");
}

#[test]
fn a_crossfade_whose_second_half_goes_silent_waits_and_still_overlaps() {
    let mut rig = rig(&[samples(0, 12.0), samples(1, 12.0)]);
    rig.send(EngineCommand::SetDsp(DspConfig { crossfade_ms: 5000, ..DspConfig::default() }));
    // Enough to begin the fade and not enough to finish it.
    rig.servers[1].misbehave(Faults { silent_from: Some(760_000), ..Faults::default() });
    rig.line_up(0, 1);
    rig.send(EngineCommand::Play);
    rig.until("the second to stall", Duration::from_secs(10), |s| {
        s.state == PlayState::Buffering && s.position > 3.0
    });
    rig.send(EngineCommand::Pause);
    rig.until("pause", PROMPT, |s| s.state == PlayState::Paused);
    rig.servers[1].misbehave(Faults::default());
    let seconds = rig.play_out().len() as f64 / 2.0 / 44_100.0;
    assert!((18.8..19.3).contains(&seconds), "12 s and 12 s with 5 s shared: {seconds}");
}
