//! Saving: the list of downloads and the threads that work through it.
//!
//! A download is not a second transfer. It opens the same one the listener may
//! be playing from, asks for all of it, and waits. What comes after is ordinary
//! file work, in an order that matters: the checksum before the tags, because
//! tagging changes the bytes, converting between the two, and the final name
//! last, so that a file which has its name is whole.
//!
//! The list is in the database and in memory, and the lock on the one in memory
//! is held while the other is written, so the two agree.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::{Condvar, Mutex, MutexGuard};
use serde::Serialize;
use sha1::{Digest, Sha1};

use super::archive::{SaveAs, SavePlan};
use super::convert::{self, Convert, Unconverted};
use super::naming::{self, Named};
use super::opener::Streams;
use super::transfer::{has_room, Lease, Stopped, Transfer, Why};
use super::{album_key, saved, Refusal, SourceId, StreamKey};
use crate::library::{artwork, tags, Library};

/// For a source that is there to be listened to.
pub(super) const NOT_SAVED: &str = "The source lets this be played and not saved";

/// Files saved at a time. One leaves a fast line idle between files, and more
/// would be a lot to ask of a free service.
const AT_ONCE: usize = 2;

/// Most rows in the list.
const MAX_ROWS: usize = 5000;

/// How often progress is published while something moves.
const PUBLISH_EVERY: Duration = Duration::from_millis(250);

/// The pause after a lost connection doubles from the first to the second.
const REST: (Duration, Duration) = (Duration::from_secs(15), Duration::from_secs(600));

/// A virus scanner may hold a new file open for a moment.
const RENAME_TRIES: u32 = 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum DownloadState {
    Waiting,
    Fetching,
    /// All of it is here and is being checked, tagged and moved into place.
    Finishing,
    Paused,
    Failed,
    Done,
}

/// One row of the Downloads page.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Download {
    pub id: i64,
    /// The stream key that is being saved.
    pub key: String,
    pub album_key: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub artwork_id: Option<String>,
    /// What it is converted to.
    pub convert: Option<Convert>,
    /// As the source declares it, 0 when it does not. Of the converted file once
    /// there is one.
    pub size_bytes: u64,
    pub state: DownloadState,
    /// Why it failed or paused by itself, or was not converted, for the listener.
    pub reason: Option<String>,
    /// Where it is, once it is done.
    pub path: Option<String>,
}

/// What changes while downloads run, small enough to send four times a second.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct DownloadsState {
    /// Goes up when the list itself has changed and is worth asking for again.
    pub revision: u64,
    pub moving: Vec<Moving>,
    /// Rows that are waiting or moving.
    pub unfinished: usize,
    /// Why nothing moves although something waits.
    pub held: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Moving {
    pub id: i64,
    pub done_bytes: u64,
}

/// What [`Downloads::add`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Added {
    pub added: usize,
    /// Already saved, or already in the list.
    pub skipped: usize,
}

struct Job {
    cancel: Arc<AtomicBool>,
    transfer: Option<Arc<Transfer>>,
}

/// Nothing is sent until this is over: the connection is gone, or the source
/// is busy, and it will be the same for the next file.
struct Hold {
    until: Instant,
    reason: String,
}

#[derive(Default)]
struct Inner {
    list: Vec<Download>,
    running: HashMap<i64, Job>,
    hold: Option<Hold>,
    /// Holds since something last worked.
    losses: u32,
    revision: u64,
    stopping: bool,
}

/// How an attempt at one file ended.
enum Ended {
    /// Where it is, and what the listener should know about it.
    Done(PathBuf, Option<String>),
    Cancelled,
    /// Worth trying again by itself, later.
    Later(String),
    NoSpace(String),
    Failed(String),
}

impl From<Refusal> for Ended {
    fn from(refusal: Refusal) -> Self {
        if refusal.passing {
            Self::Later(refusal.reason)
        } else {
            Self::Failed(refusal.reason)
        }
    }
}

/// Why a fetched file was not put in place.
enum Unfinished {
    /// It is not the file the source described.
    Damaged,
    Ended(Ended),
}

impl From<Ended> for Unfinished {
    fn from(ended: Ended) -> Self {
        Self::Ended(ended)
    }
}

/// An album's key, and the picture its files get.
type Cover = (String, Option<Arc<Vec<u8>>>);

pub struct Downloads {
    streams: Arc<Streams>,
    library: Arc<Library>,
    /// Where files go, asked for each one so that a change applies at once.
    folder: Box<dyn Fn() -> Option<PathBuf> + Send + Sync>,
    rest: (Duration, Duration),
    inner: Mutex<Inner>,
    changed: Condvar,
    /// Held while a free name is chosen and taken.
    placing: Mutex<()>,
    /// The last album's picture: the next file is usually from the same album.
    cover: Mutex<Option<Cover>>,
}

impl Downloads {
    /// Read the list as it was left. Nothing runs until [`start`](Self::start).
    pub fn new(
        streams: Arc<Streams>,
        folder: impl Fn() -> Option<PathBuf> + Send + Sync + 'static,
    ) -> Self {
        Self::resting(streams, folder, REST)
    }

    pub(super) fn resting(
        streams: Arc<Streams>,
        folder: impl Fn() -> Option<PathBuf> + Send + Sync + 'static,
        rest: (Duration, Duration),
    ) -> Self {
        let library = Arc::clone(&streams.library);
        let list = library.query(saved::list).unwrap_or_else(|e| {
            tracing::error!(error = %e, "could not read the list of downloads");
            Vec::new()
        });
        let downloads = Self {
            streams,
            library,
            folder: Box::new(folder),
            rest,
            inner: Mutex::new(Inner { list, ..Inner::default() }),
            changed: Condvar::new(),
            placing: Mutex::new(()),
            cover: Mutex::new(None),
        };
        downloads.spare(&downloads.inner.lock());
        downloads
    }

    /// Start the threads. `publish` is called with every change, at most four
    /// times a second, and not at all while nothing happens.
    pub fn start(self: &Arc<Self>, publish: impl Fn(&DownloadsState) + Send + 'static) {
        for _ in 0..AT_ONCE {
            let downloads = Arc::clone(self);
            spawn("auvyrix-download", move || downloads.work());
        }
        let downloads = Arc::clone(self);
        spawn("auvyrix-downloads-state", move || downloads.report(publish));
    }

    /// Stop everything, for good, and give the threads a moment to put away what
    /// they were writing. What was running is waiting next time.
    pub fn stop(&self) {
        let mut inner = self.inner.lock();
        inner.stopping = true;
        for job in inner.running.values() {
            job.cancel.store(true, Ordering::Relaxed);
        }
        self.changed.notify_all();
        let deadline = Instant::now() + Duration::from_secs(2);
        while !inner.running.is_empty() {
            if self.changed.wait_until(&mut inner, deadline).timed_out() {
                break;
            }
        }
    }

    pub fn list(&self) -> Vec<Download> {
        self.inner.lock().list.clone()
    }

    pub fn state(&self) -> DownloadsState {
        self.inner.lock().state()
    }

    /// Put an album in the list, or `only` these tracks of it. Asks the source,
    /// so it can take a while.
    pub fn add(
        &self,
        album: &str,
        save_as: SaveAs,
        only: Option<&[String]>,
        artwork_id: Option<String>,
    ) -> Result<Added, String> {
        if album_key(album).is_some_and(|(source, _)| source != SourceId::Archive) {
            return Err(NOT_SAVED.into());
        }
        let wanted = self.streams.archive.to_save(album, save_as, only)?;
        let here: Vec<bool> =
            wanted.iter().map(|w| saved::file_of(&self.library, &w.key).is_some()).collect();
        let artwork_id =
            artwork_id.filter(|id| artwork::thumbnail_path(self.library.cache_dir(), id).is_some());

        let mut inner = self.inner.lock();
        let total = wanted.len();
        let mut rows: Vec<Download> = wanted
            .into_iter()
            .zip(here)
            .filter(|(w, here)| !here && !inner.is_unfinished(&w.key))
            .map(|(w, _)| Download {
                id: 0,
                key: w.key,
                album_key: album.to_string(),
                title: w.title,
                artist: w.artist,
                album: w.album,
                artwork_id: artwork_id.clone(),
                convert: w.convert,
                size_bytes: w.size_bytes,
                state: DownloadState::Waiting,
                reason: None,
                path: None,
            })
            .collect();
        if inner.list.len() + rows.len() > MAX_ROWS {
            return Err("The list of downloads is full".into());
        }
        self.library
            .write(|conn| saved::insert(conn, &mut rows))
            .map_err(|e| format!("Could not write the list of downloads: {e}"))?;
        let added = rows.len();
        // An old row for the same file, failed or since deleted, makes way here
        // as it did in the database.
        inner.list.retain(|old| rows.iter().all(|new| new.key != old.key));
        inner.list.append(&mut rows);
        self.list_changed(&mut inner);
        Ok(Added { added, skipped: total - added })
    }

    /// Pause these, or everything that is not finished.
    pub fn pause(&self, ids: Option<&[i64]>) {
        let mut inner = self.inner.lock();
        for id in
            inner.change(ids, |row| row.state.is_unfinished().then_some(DownloadState::Paused))
        {
            inner.cancel(id);
        }
        self.store(&inner);
        self.list_changed(&mut inner);
    }

    /// Carry on with these, or with everything that is paused or failed. Also
    /// ends a rest: somebody who presses this wants it tried now.
    pub fn resume(&self, ids: Option<&[i64]>) {
        let mut inner = self.inner.lock();
        inner.change(ids, |row| {
            let stopped = matches!(row.state, DownloadState::Paused | DownloadState::Failed);
            stopped.then_some(DownloadState::Waiting)
        });
        inner.hold = None;
        inner.losses = 0;
        self.store(&inner);
        self.list_changed(&mut inner);
    }

    /// Take these off the list. A saved file stays where it is.
    pub fn remove(&self, ids: &[i64]) {
        self.remove_if(|row| ids.contains(&row.id));
    }

    pub fn clear_done(&self) {
        self.remove_if(|row| row.state == DownloadState::Done);
    }

    fn remove_if(&self, goes: impl Fn(&Download) -> bool) {
        let mut inner = self.inner.lock();
        let ids: Vec<i64> = inner.list.iter().filter(|row| goes(row)).map(|row| row.id).collect();
        for id in &ids {
            inner.cancel(*id);
        }
        inner.list.retain(|row| !ids.contains(&row.id));
        if let Err(e) = self.library.write(|conn| saved::delete(conn, &ids)) {
            tracing::warn!(error = %e, "could not take downloads off the list");
        }
        self.list_changed(&mut inner);
    }

    fn list_changed(&self, inner: &mut Inner) {
        inner.revision += 1;
        self.spare(inner);
        self.changed.notify_all();
    }

    /// Keep the cache from evicting what is still to be saved.
    fn spare(&self, inner: &Inner) {
        let unsaved = inner.list.iter().filter(|row| row.state != DownloadState::Done);
        self.streams.cache.spare(unsaved.map(|row| row.key.as_str()));
    }

    fn store(&self, inner: &Inner) {
        let rows: Vec<&Download> = inner.list.iter().collect();
        if let Err(e) = self.library.write(|conn| saved::update(conn, &rows)) {
            tracing::warn!(error = %e, "could not write the list of downloads");
        }
    }

    /// The state thread.
    fn report(&self, publish: impl Fn(&DownloadsState)) {
        let mut last = DownloadsState::default();
        let mut inner = self.inner.lock();
        while !inner.stopping {
            let state = inner.state();
            if state != last {
                MutexGuard::unlocked(&mut inner, || {
                    publish(&state);
                    std::thread::sleep(PUBLISH_EVERY);
                });
                last = state;
            } else if inner.running.is_empty() {
                self.changed.wait(&mut inner);
            } else {
                self.changed.wait_for(&mut inner, PUBLISH_EVERY);
            }
        }
    }

    /// A worker: take the next file, save it, and again.
    fn work(&self) {
        loop {
            let (row, cancel) = {
                let mut inner = self.inner.lock();
                loop {
                    if inner.stopping {
                        return;
                    }
                    if inner.hold.as_ref().is_some_and(|hold| hold.until <= Instant::now()) {
                        inner.hold = None;
                        self.changed.notify_all();
                    }
                    match inner.hold.as_ref().map(|hold| hold.until) {
                        Some(until) => {
                            self.changed.wait_until(&mut inner, until);
                        }
                        None => match inner.take_next() {
                            Some(next) => break next,
                            None => self.changed.wait(&mut inner),
                        },
                    }
                }
            };
            self.changed.notify_all();
            let ended = self.save(&row, &cancel).unwrap_or_else(|ended| ended);
            self.settle(&row, ended);
        }
    }

    /// Write down how `row` ended.
    fn settle(&self, row: &Download, ended: Ended) {
        let mut inner = self.inner.lock();
        inner.running.remove(&row.id);
        let was_done = matches!(ended, Ended::Done(..));
        let converted = match &ended {
            Ended::Done(path, _) if row.convert.is_some() => fs::metadata(path).ok(),
            _ => None,
        };
        let (state, reason, path) = match ended {
            Ended::Done(path, note) => {
                inner.hold = None;
                inner.losses = 0;
                (DownloadState::Done, note, Some(path.display().to_string()))
            }
            // Whoever cancelled it has already said what it is now.
            Ended::Cancelled => {
                self.changed.notify_all();
                return;
            }
            Ended::Later(reason) => {
                let rest = self.rest.0.saturating_mul(1 << inner.losses.min(10)).min(self.rest.1);
                inner.losses += 1;
                tracing::info!(reason, seconds = rest.as_secs(), "downloads are resting");
                inner.hold = Some(Hold { until: Instant::now() + rest, reason: reason.clone() });
                (DownloadState::Waiting, Some(reason), None)
            }
            Ended::NoSpace(reason) => {
                // The next file would find the same disk.
                let paused =
                    |r: &Download| r.state.is_unfinished().then_some(DownloadState::Paused);
                for id in inner.change(None, paused) {
                    inner.cancel(id);
                }
                (DownloadState::Paused, Some(reason), None)
            }
            Ended::Failed(reason) => {
                tracing::warn!(key = %row.key, reason, "download failed");
                (DownloadState::Failed, Some(reason), None)
            }
        };
        if let Some(row) = inner.list.iter_mut().find(|r| r.id == row.id) {
            // Somebody who paused it meanwhile does not need to hear that it
            // lost its connection.
            let settles = matches!(state, DownloadState::Done | DownloadState::Paused);
            if settles || row.state != DownloadState::Paused {
                row.state = state;
                row.reason = reason;
                row.path = path;
                row.size_bytes = converted.map_or(row.size_bytes, |file| file.len());
            }
        }
        self.store(&inner);
        self.list_changed(&mut inner);
        let all_done = inner.running.is_empty()
            && !inner.list.iter().any(|row| row.state == DownloadState::Waiting);
        drop(inner);
        if was_done {
            // The cached copy has served its purpose.
            self.streams.cache.tidy();
            if all_done {
                // The watch on the folder has most likely seen it already. Not
                // every disk can be watched.
                self.library.rescan();
            }
        }
    }

    /// Fetch, check and put in place one file.
    fn save(&self, row: &Download, cancel: &AtomicBool) -> Result<Ended, Ended> {
        // Closing the app at the wrong moment can leave the file in place and
        // the row unfinished.
        if let Some(path) = saved::file_of(&self.library, &row.key) {
            return Ok(Ended::Done(path, None));
        }
        let key = StreamKey::parse(&row.key)
            .ok_or_else(|| Ended::Failed("This version cannot save that kind of stream".into()))?;
        if key.source != SourceId::Archive {
            return Err(Ended::Failed(NOT_SAVED.into()));
        }

        for attempt in 0..2 {
            // The second try has a file of its own. The first may be playing.
            let cache_key =
                if attempt == 0 { row.key.clone() } else { format!("{}#again", row.key) };
            if attempt > 0 {
                self.streams.archive.forget(&key.item);
            }
            let plan = self.streams.archive.plan(&key)?;
            let lease = self
                .streams
                .cache
                .open(&cache_key, &plan.asset.url)
                .map_err(|e| failed_on_disk("Could not use the cache", &e))?;
            let len = self.fetch(row.id, &lease, cancel)?;

            let result = if plan.size_bytes == 0 || plan.size_bytes == len {
                self.finish(row, &lease, len, &plan, cancel)
            } else {
                Err(Unfinished::Damaged)
            };
            match result {
                Ok((path, note)) => {
                    lease.transfer().discard();
                    return Ok(Ended::Done(path, note));
                }
                Err(Unfinished::Ended(ended)) => return Err(ended),
                Err(Unfinished::Damaged) => {
                    tracing::warn!(key = %row.key, attempt, "a file did not match its checksum");
                    lease.transfer().discard();
                }
            }
        }
        Err(Ended::Failed("The file arrived damaged twice".into()))
    }

    /// Wait for the whole of a file. Returns its length.
    fn fetch(&self, id: i64, lease: &Lease, cancel: &AtomicBool) -> Result<u64, Ended> {
        if let Some(job) = self.inner.lock().running.get_mut(&id) {
            job.transfer = Some(Arc::clone(lease.transfer()));
        }
        lease.transfer().keep().wait(cancel).map_err(|stopped| match stopped {
            Stopped::Cancelled => Ended::Cancelled,
            Stopped::Failed(failure) => match failure.why {
                Why::Lost => Ended::Later(failure.reason),
                Why::NoSpace => Ended::NoSpace(failure.reason),
                Why::Refused => Ended::Failed(failure.reason),
            },
        })
    }

    /// Copy, check, convert, tag and name a file that has arrived. Returns where
    /// it is, and what is worth saying about it.
    fn finish(
        &self,
        row: &Download,
        lease: &Lease,
        len: u64,
        plan: &SavePlan,
        cancel: &AtomicBool,
    ) -> Result<(PathBuf, Option<String>), Unfinished> {
        self.set_finishing(row.id);
        let root = (self.folder)()
            .ok_or_else(|| Ended::Failed("There is no folder to save music in".into()))?;
        let path_as = |extension: &str| {
            let named = Named {
                artist: if plan.tags.album_artist.is_empty() {
                    &plan.tags.artist
                } else {
                    &plan.tags.album_artist
                },
                album: &plan.tags.album,
                title: &plan.tags.title,
                number: plan.tags.track_no,
                total: plan.tags.track_total,
                extension,
            };
            naming::path_for(&root, &named)
                .ok_or_else(|| Ended::Failed("The path of the download folder is too long".into()))
        };
        let from = plan.asset.extension.as_str();
        let path = path_as(from)?;
        let dir = path.parent().unwrap_or(&root);
        fs::create_dir_all(dir)
            .map_err(|e| failed_on_disk("Could not write to the download folder", &e))?;

        // Not an audio extension, so nothing takes it for a track yet.
        let part = Part(dir.join(format!("auvyrix-{}.part", row.id)));
        // Never of a lossy file, whatever the list says: the source may have put
        // another in its place.
        let into = row.convert.filter(|_| convert::is_lossless(from));
        let needed = if into.is_some() { len.saturating_mul(2) } else { len };
        if !has_room(&part.0, needed) {
            return Err(Ended::NoSpace("Not enough free disk space".into()).into());
        }
        let source =
            || lease.open_file().map_err(|e| failed_on_disk("Could not read the cache", &e));
        let sha1 = copy(source()?, len, &part.0, cancel)?;
        if plan.sha1.as_ref().is_some_and(|expected| *expected != sha1) {
            return Err(Unfinished::Damaged);
        }

        let cover = self.cover_for(&plan.album_key);
        let cover = cover.as_ref().map(|cover| cover.as_slice());
        let mut note = None;
        if let Some(into) = into {
            let made = Part(dir.join(format!("auvyrix-{}-{}.part", row.id, into.id())));
            match convert_file(&part.0, from, made, into, plan, cover, cancel) {
                Ok(made) => {
                    let path = path_as(into.extension())?;
                    let path = self.place(row, &made.0, &path).map_err(Unfinished::Ended)?;
                    return Ok((path, None));
                }
                Err(Unconverted::Cancelled) => return Err(Ended::Cancelled.into()),
                Err(Unconverted::Failed(reason)) => {
                    tracing::warn!(key = %row.key, ?into, reason, "saved without converting");
                    let kept = from.to_uppercase();
                    note = Some(format!("Could not be converted. Saved as {kept}"));
                }
            }
        }
        if let Err(e) = tags::write_saved(&part.0, from, &plan.tags, cover) {
            // The audio is what was asked for. Take a clean copy, since there is
            // no telling how far the tags got.
            tracing::warn!(key = %row.key, error = %e, "saved without tags");
            copy(source()?, len, &part.0, cancel)?;
        }
        let path = self.place(row, &part.0, &path).map_err(Unfinished::Ended)?;
        Ok((path, note))
    }

    /// Give a finished file its name.
    fn place(&self, row: &Download, part: &Path, path: &Path) -> Result<PathBuf, Ended> {
        let write = |e: io::Error| failed_on_disk("Could not write to the download folder", &e);
        File::options().write(true).open(part).and_then(|file| file.sync_all()).map_err(write)?;

        let _placing = self.placing.lock();
        let path = naming::free_name(path)
            .ok_or_else(|| Ended::Failed("Too many files have that name already".into()))?;
        // Before the rename: if the app is closed between the two, a row that
        // names no file means nothing, and a file without a row would be saved
        // a second time.
        self.library
            .write(|conn| {
                saved::remember(conn, &row.key, &row.album_key, &path.display().to_string())
            })
            .map_err(|e| Ended::Failed(format!("Could not write to the library: {e}")))?;
        let mut tries = 0;
        while let Err(e) = fs::rename(part, &path) {
            tries += 1;
            if tries == RENAME_TRIES {
                return Err(write(e));
            }
            std::thread::sleep(Duration::from_millis(100) * tries);
        }
        tracing::info!(path = %path.display(), "saved a stream");
        Ok(path)
    }

    fn set_finishing(&self, id: i64) {
        let mut inner = self.inner.lock();
        if let Some(row) = inner.list.iter_mut().find(|row| row.id == id) {
            if row.state == DownloadState::Fetching {
                row.state = DownloadState::Finishing;
                inner.revision += 1;
                self.changed.notify_all();
            }
        }
    }

    /// The picture for the files of `album`. A file is worth having without one,
    /// so nothing here is an error.
    fn cover_for(&self, album: &str) -> Option<Arc<Vec<u8>>> {
        let mut known = self.cover.lock();
        if let Some((_, cover)) = known.as_ref().filter(|(of, _)| of == album) {
            return cover.clone();
        }
        match self.streams.archive.cover_to_save(album) {
            Ok(picture) => {
                let cover = picture.and_then(|bytes| artwork::to_embed(&bytes)).map(Arc::new);
                *known = Some((album.to_string(), cover.clone()));
                cover
            }
            Err(refusal) => {
                tracing::debug!(reason = refusal.reason, "no cover for a saved file");
                None
            }
        }
    }
}

impl Inner {
    fn state(&self) -> DownloadsState {
        let unfinished = self.list.iter().filter(|row| row.state.is_unfinished()).count();
        let mut moving: Vec<Moving> = self
            .running
            .iter()
            .map(|(id, job)| Moving {
                id: *id,
                done_bytes: job.transfer.as_ref().map_or(0, |transfer| transfer.fetched()),
            })
            .collect();
        moving.sort_unstable_by_key(|moving| moving.id);
        let held = self.hold.as_ref().filter(|_| unfinished > 0).map(|hold| hold.reason.clone());
        DownloadsState { revision: self.revision, moving, unfinished, held }
    }

    fn is_unfinished(&self, key: &str) -> bool {
        self.list.iter().any(|row| {
            row.key == key && (row.state.is_unfinished() || row.state == DownloadState::Paused)
        })
    }

    /// The first row that waits. One that was paused and resumed may still have
    /// its old worker winding down, and is left for that.
    fn take_next(&mut self) -> Option<(Download, Arc<AtomicBool>)> {
        let running = &self.running;
        let row = self
            .list
            .iter_mut()
            .find(|row| row.state == DownloadState::Waiting && !running.contains_key(&row.id))?;
        row.state = DownloadState::Fetching;
        row.reason = None;
        self.revision += 1;
        let cancel = Arc::new(AtomicBool::new(false));
        self.running.insert(row.id, Job { cancel: Arc::clone(&cancel), transfer: None });
        Some((row.clone(), cancel))
    }

    /// Give rows the state `to` says, among `ids` or all. Returns which changed.
    fn change(
        &mut self,
        ids: Option<&[i64]>,
        to: impl Fn(&Download) -> Option<DownloadState>,
    ) -> Vec<i64> {
        let mut changed = Vec::new();
        for row in &mut self.list {
            if ids.is_some_and(|ids| !ids.contains(&row.id)) {
                continue;
            }
            if let Some(state) = to(row) {
                row.state = state;
                row.reason = None;
                changed.push(row.id);
            }
        }
        changed
    }

    fn cancel(&self, id: i64) {
        if let Some(job) = self.running.get(&id) {
            job.cancel.store(true, Ordering::Relaxed);
        }
    }
}

impl DownloadState {
    fn is_unfinished(self) -> bool {
        matches!(self, Self::Waiting | Self::Fetching | Self::Finishing)
    }
}

/// A file being made, deleted unless it was renamed first.
struct Part(PathBuf);

impl Drop for Part {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

/// Convert a checked file into `made`, and tag that: first what its maker put in
/// the source, then what every saved file gets.
fn convert_file(
    source: &Path,
    extension: &str,
    made: Part,
    into: Convert,
    plan: &SavePlan,
    cover: Option<&[u8]>,
    cancel: &AtomicBool,
) -> Result<Part, Unconverted> {
    let finish = convert::convert(source, &made.0, into, cancel)?;
    if let Err(e) = tags::carry_over(source, extension, &made.0, into.extension()) {
        tracing::warn!(error = %e, "the source's own tags were left out");
    }
    tags::write_saved(&made.0, into.extension(), &plan.tags, cover)?;
    if let Some(gapless) = finish.gapless {
        tags::write_gapless(&made.0, &gapless)?;
    }
    Ok(made)
}

/// Copy the first `len` bytes of `from` to a new file and return their SHA-1,
/// taken from what was read, so that the check covers the cache as well as the
/// network.
fn copy(from: File, len: u64, to: &Path, cancel: &AtomicBool) -> Result<String, Ended> {
    let write = |e: io::Error| failed_on_disk("Could not write to the download folder", &e);
    let mut from = from.take(len);
    let mut to = File::create(to).map_err(write)?;
    let mut hash = Sha1::new();
    let mut buffer = vec![0u8; 256 * 1024];
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(Ended::Cancelled);
        }
        let n = match from.read(&mut buffer) {
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(failed_on_disk("Could not read the cache", &e)),
        };
        if n == 0 {
            break;
        }
        hash.update(&buffer[..n]);
        to.write_all(&buffer[..n]).map_err(write)?;
    }
    Ok(hash.finalize().iter().map(|byte| format!("{byte:02x}")).collect())
}

fn failed_on_disk(what: &str, e: &io::Error) -> Ended {
    if e.kind() == io::ErrorKind::StorageFull {
        return Ended::NoSpace("Not enough free disk space".into());
    }
    Ended::Failed(format!("{what}: {e}"))
}

fn spawn(name: &str, run: impl FnOnce() + Send + 'static) {
    if let Err(e) = std::thread::Builder::new().name(name.into()).spawn(run) {
        tracing::error!(error = %e, name, "could not start a thread for downloads");
    }
}
