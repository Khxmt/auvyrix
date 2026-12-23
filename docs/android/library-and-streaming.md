# Android library, streaming and downloads

**Design only.** See the [status](README.md). The database, the scanner, the sources and the transfer are the
desktop's: [the library](../architecture.md#the-library), [streaming](../streaming.md). What differs is that
Android stands between an app and the files.

# The library

## Permissions

| Android | Permission | Gives |
|---|---|---|
| 13 and later | `READ_MEDIA_AUDIO` | Audio files made by other apps |
| 11 and 12 | `READ_EXTERNAL_STORAGE`, with `maxSdkVersion="32"` | The same, and other media |
| 13 and later | `POST_NOTIFICATIONS` | Download progress in the notification area |

- **Asked for when it is needed**: on the first visit to Library, with a sentence saying why. Not at launch.
- **Refused, the app still works.** Discover, streaming and what Auvyrix itself saved need no permission. The
  library says what is missing and has a button for it.
- **"All files access" is not requested.** It would make the rest of this page simpler. Google Play
  [keeps it for apps such as file managers](https://support.google.com/googleplay/android-developer/answer/10467955) and
  names access to media files as a use it refuses. It is also far more than a music player should hold.

**The minimum is Android 11 (API 30).** From there an app can
[open shared media by its path](https://developer.android.com/training/data-storage/shared/media), and there is
one confirmation for a group of files. Android 10 has neither without opting out of its own storage rules.
Supporting it would be a second way of doing everything on this page.

## Paths stay the identity

A track is a path everywhere: in the database, queue, playlists and history, and in the engine. On Android it
goes on being one, such as `/storage/emulated/0/Music/Artist/Album/01.flac`.

The other choice was MediaStore's `content://` addresses. They change when a card is reformatted or the
media database is rebuilt, they mean nothing to `lofty` or Symphonia, and every table would have to change.
An address is looked up from the path at the moment something has to be written or deleted, and is not kept.

## Scanning

`library/scanner.rs` walks the configured folders and compares size, time and `tag_rev`. That works by path and
is unchanged. The tags come from our own reader and not from MediaStore, so the two platforms show the same
library for the same files.

| Question | Answer |
|---|---|
| Which folders? | The shared `Music` folder to begin with. More are chosen on the Folders screen |
| What does Folders list? | Volumes from the host, where Windows has drives: shared storage, and an SD card |
| When to rescan? | MediaStore's [version and generation](https://developer.android.com/training/data-storage/shared/media) are compared when the app opens, and a scan runs only if they moved. Windows does not scan at launch; here the check costs almost nothing |
| Changes while open? | `library/watcher.rs`, if it proves reliable on shared storage. Otherwise MediaStore's change notice |
| What is left out? | `Ringtones`, `Notifications`, `Alarms`, and folders holding a `.nomedia` file |

Reading in no particular order through a path can be
[up to twice as slow](https://developer.android.com/training/data-storage/shared/media) as in order. Tag
reading jumps about, so the first scan of a large library is measured in A2, on a real phone. `rayon` uses every core,
which is right on a desktop and may make a phone hot; the number of threads may need a limit.

A scan that the listener started goes on while the app is visible. It is not worth a service of its own: it
resumes from what it has.

## Files that are not audio

`READ_MEDIA_AUDIO` covers audio. A `folder.jpg`, an `.lrc` beside a song and an `.m3u8` are not audio, so by path
they are expected to be invisible.

| Feature | Without them | With a folder grant |
|---|---|---|
| Covers | Embedded art, which most files have | `folder.jpg` too |
| Lyrics | Embedded, and LRCLIB | `.lrc` files too |
| Playlists | Made in the app | m3u import and export, by the system's file picker |

The grant is Android's folder picker (`ACTION_OPEN_DOCUMENT_TREE`), offered once in Settings → Library as
"Also read covers and lyrics from this folder". The host reads the small files and passes on their bytes, which
are held to the limits they have now. Asking for `READ_MEDIA_IMAGES` instead would put the listener's
photographs within reach, for the sake of `folder.jpg`. It is not asked for.

## Writing to files

An app may change its own files. For anyone else's, which is most of a music library, the listener is asked, in a
[dialog drawn by Android](https://developer.android.com/training/data-storage/shared/media).

| Action | Android | In place of |
|---|---|---|
| Edit tags or cover, embed lyrics | `createWriteRequest` | A plain write |
| Delete duplicates | `createTrashRequest` | The Recycle Bin |
| Delete for good | `createDeleteRequest` | Unlinking |

- **One dialog for a batch.** Twelve tracks of an album are one request, never twelve.
- **The dialog needs the app on screen.** Edits to the playing file wait in `PendingTagWrites` until the track
  changes, which may be an hour later with the screen off. So permission is asked for at Save, and the write waits.
  Whether the grant is still good by then has to be tried; if not, the edit is kept and asked about at the next opening.
- **Embedding fetched lyrics is off** by default, or each song would raise a dialog. They are shown either way.
- **Refused is not failed.** The edit is dropped, the row in the database is not changed, and the message says so.
- **A row goes only when the file has gone**, read back afterwards. The rule from the desktop stands.

`lofty` writes through a path. Whether a path may be written after the request, or only the descriptor
Android hands back, is to be tried in A2. `lofty` can take an open file, so either will do.

# Streaming

`stream/` is Rust over HTTPS and should not notice the platform. Every rule in
[streaming.md](../streaming.md) holds: the same sources and [what counts as one](../streaming.md#what-counts-as-a-source),
the same limits, checks on addresses, and the
[engine thread that never waits for the network](../streaming.md#the-engine-thread-must-not-wait-for-the-network).
Spotify, YouTube and the like are out of scope here for the reasons they are there.

What a phone adds:

| | |
|---|---|
| **Mobile data** | A new setting, on by default: on a metered network, play the smaller file where there is one, and do not save until Wi-Fi. A FLAC is [about 400 MB an hour](../streaming.md#limits) |
| **Changing networks** | Leaving the house drops every connection. The transfer retries for about 30 seconds already. The host reports a new network, so that it retries at once |
| **Disk space** | `free_disk_bytes` has to be written for Android. Today it answers "unknown", which counts as enough |
| **The cache** | In the app's cache directory, 512 MB. Android may empty it at any time, so a file that has vanished is fetched again and is not an error |
| **Plain HTTP** | Android blocks it by default, and nothing built needs it. Radio stations in 7d may, and that is decided there |

Jamendo plays and does not save, with the listener's own ID, as [its terms require](../jamendo.md). It is
[not to be released](../roadmap.md#7e--more-sources) before Jamendo has answered, on Android as on Windows.

## Downloads

The list, the order, the checksums, the tagging and the conversion to ALAC are in Rust and stay there. Android
decides two things: when an app may transfer, and where a file may go.

### Being allowed to run

| Android | Runs under |
|---|---|
| 14 and later | A [user-initiated data transfer job](https://developer.android.com/develop/background-work/background-tasks/uidt), which is made for this |
| 11 to 13 | A foreground service of type `dataSync` |

`dataSync` is not used on newer versions because an app targeting Android 15 or later gets
[six hours in a day](https://developer.android.com/develop/background-work/services/fgs/timeout) of it.

- The job must be scheduled while the app is visible. Pressing Save is.
- When Android stops the job, the downloads rest and keep their range maps. The page says why, as for a lost
  connection.
- After a restart of the phone nothing resumes by itself. It does when the app is next opened, which is what the
  desktop does.
- The playback service would keep the process alive too. Downloads do not lean on it, or pausing the
  music would stop them.

### Where a file goes

The desktop writes `auvyrix-<id>.part` in the download folder, tags it, and renames it into place. On Android
that is wrong twice:

- `audio_dir()` is likely to be a directory of the app's own. Tauri
  [says so for videos](https://v2.tauri.app/blog/tauri-2.12/). Files there are deleted with the app, and other
  players do not see them.
- The shared Music folder is for audio files. A file called `.part` may be refused.

So a file is finished first and published second:

```
 cache file ─▶ app's own storage: copy, SHA-1, convert, tag ─▶ publish_file
                                                                   │
                         Music/Auvyrix/<artist>/<album>/<track>  ◀─┘  (pending until whole)
```

The host adds it through MediaStore, marked as pending until it is complete, so another app never sees half a song.
The file belongs to Auvyrix, which can then edit and delete it with no dialog, and needs no permission for either.
That ownership does not survive reinstalling the app.

Names are made by `stream/naming.rs`, whose rules are for Windows and stricter than Android's. The check
that a path stays inside its folder is kept.

The cost is a second copy for a moment. Disk space is checked for both.

# Secrets and data

| What | Where |
|---|---|
| Settings, `library.db` | The app's private storage, which other apps cannot read |
| The Jamendo ID | Encrypted with a key held by [Android Keystore](https://developer.android.com/privacy-and-security/keystore) |
| Thumbnails, streams | The cache directory |

- **No command returns the ID**, as on Windows.
- **Backup is limited to settings and playlists.** The rest of the database describes files that another phone
  does not have, and a Keystore key does not travel, so a restored ID could not be read. A secret that cannot be
  decrypted is treated as absent and asked for again. Playlists are in `library.db` with everything else, so this
  needs an export of its own. Until it exists, backup is off.
- **Privacy** is as [described for the desktop](../streaming.md#untrusted-input). There is no analytics, and the
  Android build adds none.
