# Auvyrix streaming and downloads

**Status: stages 7a to 7c are built, and Jamendo from 7e** — searching the Internet Archive, playing what
is found, saving it to the library and converting it, and searching and playing Jamendo with an ID of the
listener's own. Radio, podcasts and the user's own servers are design only. This is phase 7 of the
[roadmap](roadmap.md). It was written before the code so the hard decisions could be argued about
while they were still cheap, and as a stage lands its part is rewritten to describe what the code
does. Sections about something not built say so.

The aim: search an open catalogue, play a track or an album without signing in to anything, and
save it to the library from the same transfer that is playing it.

## What was looked at first

[SoundBound](https://github.com/Shabinder/soundbound-extensions-lib) plays and downloads without
an account, so its public repository was read to see how (2026-12-22). That repository is the
*interface* its sources implement. The sources are published there only as compiled packages,
which were not opened, and the app itself is not in it. What the interface shows, and what it
only implies:

| Question | Answer | Basis |
|---|---|---|
| How does it play Spotify without a login? | Metadata and audio are separate jobs. One source names the track; another is searched for a recording that matches it (`findBestMatchURL`, `matcher/`) | The split and the matcher are in the interface. Which service supplies the audio for a given track is implied |
| Who fetches the bytes? | The app. A source returns a request: a URL and headers, or an ordered list of segments to join | Interface |
| How does it stream and download at once? | Playback and download take the same request object, over ranged HTTP, with a call to renew a URL that has expired | Interface. Whether one transfer serves both is not visible |
| Does it convert to M4A, MP3 or FLAC? | Mostly it has no need to: the format is whatever the source delivers. Segments are joined into a fragmented MP4 and remuxed into the target container, which changes the wrapper and not the audio | Interface comments. Any re-encoding would be in the app |
| What about encrypted services? | A request can carry a cipher and a key for the app to apply | Interface |

Auvyrix takes one general idea from this, that a source resolves an item to a request and the host
does the transfer. No code is copied. The matching and decryption rows are not carried over, for
the reason below.

## What counts as a source

A source belongs here when whoever runs it offers the audio for free streaming, and it can be
saved when they offer that too.

Spotify, YouTube, Apple Music, Deezer, Tidal, SoundCloud, Saavn and Gaana do not qualify.
Fetching their catalogues without an account means copying commercial recordings without
permission, in some cases by removing encryption, so there is no source for them, no matching of
their links to audio found elsewhere, and no field in `RemoteAsset` for a decryption key. This is
in the roadmap's out-of-scope list and is not a gap waiting for a contributor.

| Source | Play | Save | Account | Checked |
|---|---|---|---|---|
| Internet Archive | yes | yes, where the item allows it | none | search, metadata and a ranged read of a FLAC, 2026-12-22 |
| Radio Browser | yes | no | none | station search, 2026-12-22 |
| Podcasts by RSS | yes | yes | none | not yet |
| Jamendo | yes | no, unless Jamendo agrees | the listener's own free developer ID | terms and API pages, 2026-12-22; search, albums and ranged reads with a real ID, 2026-12-23 |
| Subsonic, Navidrome, Jellyfin | yes | yes | the user's own server | not yet |
| DLNA / UPnP | yes | no | none, local network | not yet |

**Jamendo needs an ID from each listener.** Its API wants a `client_id`, and its terms forbid
disclosing one, which shipping it in an open-source build would do. Only the `client_id` is used:
the client secret belongs to the OAuth2 grant this app does not use, must stay secret, and is never
asked for or stored. The terms also rule out offline access, so it plays and does not save unless
Jamendo agrees. What was built, and why so, is in [jamendo.md](jamendo.md); how a listener gets an ID is
in [jamendo-client-id.md](jamendo-client-id.md).

**Openverse was tried and dropped.** It indexes Jamendo and others with no key, but its response
headers put anonymous search at 10 requests a day.

### The Internet Archive's rules

The Archive hosts uploads from anyone, so an item being there is not evidence that its uploader
could offer it. The source therefore searches a narrow part of it:

- the `etree` collection, which is live recordings by artists who permit taping and trading. It
  held 269,300 items with FLAC when checked
- the `netlabels` collection
- any other audio item only when it declares a Creative Commons or public-domain licence

Permission is marked in three places, checked against live items on 2026-12-22 and pinned by
fixtures cut from them:

| Marked | Means | Here |
|---|---|---|
| `access-restricted-item` and the `stream_only` collection | May be heard and not kept. Most Grateful Dead soundboards are this | Listed and played, with no Save. The rule is checked again when a download runs |
| `access-restricted-item` alone | A loan | Not listed, and refused if a key names it |
| `private` on one file | The Archive answers 401 for it. On a stream-only item these are the FLACs | Left out, so the item plays as MP3 |

The rule is applied again when a track is played, not only when it is searched for, because a key
can come from an old playlist.

The licence and a link to the item's page are shown on the album. Both are written into a
saved file's comment tag, because a Creative Commons licence usually asks for attribution and a
file that has lost its source cannot give it.

### Recording details

A checksum proves the download is the source's file. It says nothing about how that file was made.
A FLAC can hold a pocket recorder in a crowd, a feed from the mixing desk, or an MP3 somebody
converted, and all three are valid FLACs. So the album page shows what the uploader wrote about the
recording, before anything is saved:

| Shown as | Archive field | Example |
|---|---|---|
| Recorded from | `source` | `Audience` |
| History | `lineage` | `AUD > Yamaha Pocketrak PR7 > Soundforge > FLAC` |
| Recorded by | `taper` | |
| Transferred by | `transferer` | |

Of the 269,302 `etree` items with FLAC on 2026-12-22, 93% had a `source` and 81% a `lineage`. Almost
no netlabel release has either, which is ordinary for a studio release and not a fault. A missing
field is left out, and when all four are missing the page says no recording details were given.

- **Search results carry the start of `source`**, since one concert is often there several times from
  different recordings and that line is how to tell them apart.
- **The words are the uploader's**, shown as written under a label that says so. They are free text of
  any length, so they are bounded and rendered as text like everything else from a source.
- **Nothing is concluded from them.** An MP3 step in the history is a reason for doubt and the
  listener can read it there. Auvyrix does not score a recording, or search the text for "SBD".
- **There is no "verified lossless" badge.** Software can find a file suspicious and cannot prove one
  genuine. The format badge goes on meaning what the file declares: codec, rate and depth.
- **Saving keeps them.** `source` and `lineage` go into the comment tag with the licence and the link,
  after whatever comment the file already had and without repeating what it says.

### Limits

Auvyrix sets no cap on listening. The sources can, and none of them promises unlimited use. What was
found on 2026-12-22:

| Source | Limit |
|---|---|
| Internet Archive | No figure found for audio. It [blocks heavy automated traffic](https://blog.archive.org/2026/09/15/an-update-on-wayback-machine-access/) to the Wayback Machine, so the same is assumed possible here |
| Radio Browser | No official figure found for the directory. The audio comes from each station, which can be full or offline |
| Podcasts | Whatever the show's host sets |
| Jamendo | [Non-commercial use](https://devportal.jamendo.com/api_terms_of_use), and an [error for exceeding its rate](https://developer.jamendo.com/v3.0/response-codes). [35,000 requests a month](https://developer.jamendo.com/v3.0) |
| The user's own server | The server and the connection |

Jamendo's is counted against the ID or the address, so with an ID of their own each listener has the
whole allowance.

So as little is asked for as possible. A search answer is remembered for five minutes, a shelf of the
home page for an hour and an album page for a day (at Jamendo an hour), a search is sent when typing pauses and not on every key, and a track still in the
cache is not fetched again. When a source says to wait, nothing is sent until the wait is over, and
the page says how long it is. An album saves two files at a time.

The listener's own connection is a limit too. Roughly, per hour: 60 MB for a 128 kbps station, 90 to
145 MB for MP3, and 400 MB for the CD-quality FLAC that was checked. `streaming.prefer` picks which
one is *played* where a source has both, `original` or `smaller`. It does not decide what is
*saved*: Save lists every format the album has, with its size, and marks the one that is being played.
Any other is a second file to fetch.

**Saving and listening share the connection.** Nothing slows a download down for the track that is
playing, so on a slow line saving an album can make it stop to buffer.

### The home page

Discover opens on a page to browse: a banner, and shelves of what was streamed lately, concerts played
on this day of the year, the week's most played concerts and artists, and netlabel releases by
popularity and by date. Every list but the first is a search like any other, held to the same part of
the Archive.

**The greeting comes from the clock.** Windows keeps the time of where the computer is, so the page
says good morning, afternoon or evening without asking for a location. The date for *On this day* is
read the same way, and sent with that search.

**Opening the page asks the Archive for five lists and the pictures in view.** It is the one place where
something is sent before the listener has typed or played anything. The page can be hidden in the
settings, and then nothing is.

**A shelf is thinned.** One night is often there from several recordings, and the most played fifty
concerts of a week can be by seven bands. A shelf takes one recording of a night and at most three
concerts by one artist.

**Pictures** are the small ones the Archive keeps for each item, fetched when a tile comes into view,
four at a time. For audio that came without a picture the Archive draws a strip of waveform, which is
recognised by its shape and not used. The concert's artist has a page of their own, so theirs is shown
in its place. When there is neither, the tile shows a glyph. One
that could not be fetched is tried three more times. An album's page swaps in the uploader's
full-size cover if there is one, and passes it to its tracks already in the queue. Which picture
belongs to what is kept in `stream-covers.tsv` in the cache directory, so each is fetched once.

## One player

There is no second player for streaming. Discover, Radio, Podcasts and Servers are places to find
something; playing it uses the queue, engine, now-playing bar, full-screen player, mini player, tray
and media keys that a local file uses. One queue or playlist can hold both, and local files play with
no connection, as they do now. Two players would be two sets of controls to keep in step, and two
claims on one exclusive device.

A streamed track differs in three ways the listener can see. It can be `Buffering`. A live station
has no length and no seeking. Its tags, lyrics and artwork cannot be edited until it is saved, when
it becomes an ordinary file in the library.

## The shape

```
 source.resolve(key) ─▶ RemoteAsset { url, extension, labels, duration, keep }
                                 │
             transfer thread ─▶ cache file + map of the ranges present
                                 │                          │
         ProgressiveSource (Read + Seek) ─▶ Decoder     whole, and Save was pressed
                                 │                          │
                     engine ─▶ ring ─▶ device       verify ─▶ tag ─▶ library
```

A source is anything that implements `Source` in `stream/mod.rs`: search, shelves, albums, pictures, and
resolving a key. `Streams` finds the one a key belongs to by its first part. Saving is not in the trait,
since only the Archive offers it. `keep` is false for Jamendo: the file is deleted when nothing reads it
any more, and no note is written about it.

### The transfer

A track is fetched into a file in the app's cache directory, beside a note of which byte ranges are
really in it. The file is asked for in ranges, 256 KB at first and doubling to 8 MB over one
connection, and never more than 16 MB past the listener: somebody skipping through an album should
not have fetched all of it.

Seeking to a part that is not there starts a new request at that offset, unless it is within 512 KB
of what is already arriving, which is quicker to wait for. A server that ignores `Range` and answers
`200` gives a track that plays from the start, and the seek bar works once all of it is here.

The length has to match on every answer, and so does the `ETag` when it comes from the same host.
Two of the Archive's mirrors may tag one file differently. If either changes the track stops, and
what was fetched is thrown away: two halves of different files would play as one.

The cache has a size limit and drops the least recently played file first, never one that is open. A
file without its note, which is what a crash leaves, is deleted. Clear, under Settings → Streaming,
empties it at once and leaves the limit alone. It spares what is open and what is still to be saved.

**Save does not start a second download.** It asks the first one for the whole file, and goes on when
the listener moves to another track. The transfer then ignores the 16 MB limit, runs to the end, and
goes back for whatever a seek skipped. The listener still comes first: a jump to a part that is not
there moves the fetch to it. While a file is on the list and not saved, the cache does not evict what
it has of it.

### The engine thread must not wait for the network

The existing rule is that the output callback never blocks. This is one above it. The engine thread
is where Pause, Stop and volume are handled, so if it sat in a socket read the transport would stop
answering. A `Read` over a download is exactly that trap, and the decoder is only one of the places
it is sprung:

| Where the engine touches the file | What happens for a stream |
|---|---|
| `load` opens and probes it, and reads its tags | A worker does both and answers with `EngineCommand::Opened`. Until then the state is `Buffering` |
| `set_next` pre-opens the next track | The same worker, once the current track is fetched or 16 MB ahead, so that the two do not compete |
| `decode_into_pending` decodes the next block | It first asks whether a second of audio is there. If not it decodes nothing |
| `seek` moves the decoder | The decoder goes to a worker, seeks there, and comes back with `EngineCommand::Sought`. Pause and Stop work while it is away. A second seek cancels the first |
| `Crossfade::fill` decodes the incoming track | The fade does not begin until the incoming side is four seconds ahead, and pauses if it falls behind |

A `Load` is the same command for a file and a stream. The engine sees the key and starts the worker
itself, so the tray, the media keys and the queue needed no changes.

**A read on the engine thread never waits, not even briefly.** "A second of audio" is a guess about
how much the next packet needs, so a read can still find nothing. It then fails at once and marks the
stream *starved*. The demuxer has lost its place by then, so a worker seeks it back to the last frame
it gave, and the half second in the ring plays on meanwhile. Waiting with a short deadline was the
first design. It was dropped because every short wait is a Pause that answers late.

Every answer from a worker carries the number of the request it belongs to. One that arrives after
the listener has moved on is dropped, and the worker itself is told to give up.

**The ring holds half a second** (`RING_SECONDS`). That covers scheduling and not a network, so the
cushion is the file. Playback starts once four seconds are there, and after a stall it waits for four
again and not one, or a slow connection would stutter instead of pausing.

**Opening reads only the front of the file.** Symphonia looks for tags at the far end first when it
is told how long a file is, which on a stream is a second place to fetch from. The length is
therefore withheld until something has been read. ReplayGain is read for FLAC, whose tags are at the
front, and not for a streamed MP3.

### Running dry is not the end of the track

For a file, a decode error ends the track, the engine stops, and the state pump reads *playing, then
stopped* as a track that finished. With a network that would mean one lost connection walks the whole
queue, failing each track in turn.

So the two are told apart. A stall is `Buffering`, with the device paused, so nothing is skipped and
no silence is added. A transfer that has failed for good stops the engine with the reason in
`EngineSnapshot.stream.failure`, the track stays on screen, and `queue_transition` does not advance
past it. Play then tries again from the position that was reached.

### What stays as it is

- **The output callback.** It reads the ring and copies. It does not know a stream from a file, and
  the allocation audit runs over it unchanged.
- **The bit-perfect conditions.** A FLAC over HTTP is the same samples as a FLAC on disk, so it is
  judged by the same [four conditions](architecture.md#the-bit-perfect-conditions), and there is no
  fifth for where the bytes came from.
- **The webview's reach.** `src/` makes no network calls. Remote covers are fetched in Rust, go
  through the same size and dimension caps as embedded art, and are served from the thumbnail
  cache. The CSP does not change.

## Identity

`QueueItem.path` is a string the queue, playlists, history, tray and media overlay already pass
around. A streamed track puts a key there in place of a path:

```
stream:archive/<item>/<file>
stream:jamendo/a<album>/<track>
```

The `archive` and `jamendo` sources exist so far; radio and podcasts are planned (phase 7d).
A key names the item and never a URL, because a URL can expire or move to another server and a saved
playlist must still work next year. Each part is percent-encoded. No Windows path can be mistaken
for one: the scheme is longer than a drive letter.

Code that treats `path` as a file has to branch. `commands/mod.rs` checks `is_file()` for tags,
lyrics and artwork, and these refuse a stream key by name instead of reporting a missing file.
Exporting a playlist to m3u writes the item's public address, since no other player knows the key.
No lyrics are looked up for a stream: the match is made from a file's tags, and there is no file.

Once a track is saved, the library remembers which key it came from. Playing that key plays the local
file, with no connection, and search results and the album page show it as saved. If the file has been
deleted or moved since, the key plays from the source again and the track can be saved again.

## Formats

**The default is the source's own file.** Its audio is not touched; only tags are written. Where a
source offers several, as the Archive does with FLAC, MP3 and Ogg Vorbis, the listener picks one,
and that costs no conversion at all. A track that lacks the chosen format is saved as the best it has,
and the menu says how many tracks have it.

| From | To | |
|---|---|---|
| any | itself | **Original**, the default. The source's quality exactly |
| FLAC, WAV, AIFF | M4A with ALAC | **M4A lossless**. The same samples, at about the size of a FLAC |
| FLAC, WAV, AIFF | M4A with AAC, 256 kbps | Smaller. Some detail is removed for good |
| FLAC, WAV, AIFF | MP3, 320 kbps | The same, for players that read nothing newer |
| MP3, AAC, Ogg | FLAC or ALAC | **refused** |
| MP3, AAC, Ogg | another lossy format | **refused** |

`.m4a` names a container and says nothing about quality: AAC inside it is lossy and ALAC is not. The
two are therefore separate choices, never one called "M4A". Auvyrix already plays both.

No choice improves on the source. With a conversion set as the default, a source that only has MP3 is
still saved as that MP3.

Lossy to FLAC or ALAC is refused because it cannot restore what was discarded. The result is a larger file
that says it is lossless, and the library's quality filter and duplicate scoring would believe it.
Lossy to lossy loses more each time.

### The encoders

ALAC is written by an encoder of our own, and AAC and MP3 by the ones in Windows, through Media
Foundation. FFmpeg is not shipped. A trial of the Windows encoders came first, and this is what it
found on Windows 11 build 26300:

| Windows' encoder | Finding | So |
|---|---|---|
| ALAC | Exact on music. A packet that goes from silence to loud noise makes it write past its own memory, which ends the process | Not used |
| AAC | Offers up to 320 kbps, at 44.1 and 48 kHz only. At 256 kbps tones are level to 20 kHz; at 192 it cuts above 18 kHz. The first 512 samples of a track come out damaged | Used at 256 kbps, with silence in front |
| MP3 | Offers up to 320 kbps, level to 20 kHz. Leaves out some of the end of what it is given | Used at 320 kbps, with silence after |

The AAC and MP3 encoders were then given some thousands of files made to break an encoder, and neither
crashed. No listening test was done.

The library with the Windows encoders is looked up while the app runs. The editions of Windows sold
without media features do not have it, and an app linked to it would not start there. On such a machine
AAC and MP3 are not in the menu, and M4A lossless still is.

### What is done with the samples

- **ALAC** gets them as they are, at any rate and up to 32 bits, in mono or stereo.
- **AAC and MP3** get 16 bits, with dither when the source has more. 88.2 and 176.4 kHz become 44.1, and
  96 and 192 kHz become 48, through the resampler that shared mode uses.
- **More than two channels**, floating-point files, and other rates for AAC and MP3 are not converted.

### No gap between tracks

A lossy encoder adds silence at both ends of a track, and between two songs of a concert that is a gap.
What was added is written down where players look for it: an edit list and an `iTunSMPB` tag in an M4A,
and the header LAME introduced in an MP3. Auvyrix reads the last two. The `iTunSMPB` tag is honoured in
any AAC file that has one, so an album bought from iTunes loses its gaps too, but only when its numbers
add up to the length of the file. ALAC needs none of this, since its last packet is as long as the music.

### Nothing is taken on trust

The converted file is decoded and compared with its source before it takes the source's place. For ALAC
every sample must be the same. For AAC and MP3 the number of frames must be the same, and the difference
from the source must be smaller than the music itself, which a shift of a few samples already fails. When
the comparison fails, or the file cannot be converted, the source's own file is saved and the
Downloads page says so.

**Not playable:** Opus, which many stations and some podcasts use, has no decoder in the current
backend. HLS stations need a playlist reader that is not planned. Both are filtered out of results
instead of being listed and failing. HE-AAC is common in radio and has to be tested in 7d.

## Saving

1. The transfer finishes and the size is compared with what the source declared.
2. The file is **copied** to a temporary name in the download folder, and its SHA-1 is taken on the way
   and compared too. The cache file may be playing, and writing tags into a file under its decoder
   shifts the audio being read; the copy avoids needing the deferral that `PendingTagWrites` exists for.
   A mismatch discards both and fetches the file once more, then fails. An item that gives no checksum
   is held to its size only.
3. The copy is tagged: title, artist, one album name for every track, album artist, track number, and
   the comment. The year and the cover are added only where the file has none, and everything else its
   maker wrote stays. A file that cannot be tagged is saved without.
4. It is renamed into place. The folder is one the library watches, so it is indexed like any other
   new file. The first save adds the folder to the library if no folder there covers it.
5. The copy in the cache is dropped.

The checksum comes first because tagging changes the bytes. The rename comes last so a file with
its final name is always whole. The checksum comes from the same server as the file, so it shows
damage on the way and not dishonesty at the source.

The folder is `<download folder>\<artist>\<album>\<track> <title>.<ext>`. Every part comes from a
stranger, so each is stripped of separators, reserved characters, reserved names (`CON`, `NUL`),
trailing dots and excess length, and the joined path is checked to still be inside the folder. An
existing file is never overwritten: the new one is called `<name> (2)`.

An album is a list of these, two at a time. The list is in the database, so it survives a restart,
and a partial file resumes from its range map. After a crash that map is missing, and the file starts
again. If the server's file has changed since, by `ETag` or size, it starts again too: two halves of
different files would pass for one until the checksum.

The Downloads page shows the list, with pause, resume and remove for a row or for all of it. Taking a
finished row off leaves its file. A lost connection is not a failure: downloads rest, for 15 seconds at
first and up to 10 minutes, and the page says why. Resume ends the rest.

Two tables hold this, added by schema version 9 of the library database. `downloads` is the list, and
`saved_streams` is which file each key became, which is kept when the list is cleared. A build from
before 7b finds the newer database and runs without a library.

## Untrusted input

Everything a source sends is input from outside.

- **Limits.** Every response has a size and a time limit, in the manner of `library/lyrics.rs`. An
  audio file is held to its declared size, and to a ceiling when none is declared.
- **Disk space** is checked before a transfer starts.
- **Addresses.** The Archive and Jamendo are HTTPS only, redirects included, and Jamendo's audio and
  pictures are only fetched from `jamendo.com` and hosts under it. Opening an album's page in the browser takes its key and builds the address in Rust; no command opens an
  address it is given. Radio and podcast addresses
  come from strangers and may be plain HTTP; they will never be followed to a private network address.
  The user's own server and DLNA are the exception, being on one.
- **Text.** Titles and descriptions are rendered as text. A podcast description is HTML, and is
  reduced to text in Rust before it crosses the bridge.
- **XML.** The parser for RSS and DLNA must not expand external entities.
- **Secrets** are kept in Windows Credential Manager, not in `settings.json`: the Jamendo ID now, and
  the password for a server later.
- **Logs.** The HTTP client's own log lines are always dropped. They hold whole addresses, and a Jamendo
  address holds the listener's ID.
- **Privacy.** Requests carry the app's name and version and nothing about the user, except that those to
  Jamendo carry the listener's own ID, as Jamendo requires. Nothing is sent
  to a source until its page is opened or one of its tracks is played or saved, with one exception:
  downloads that were unfinished when Auvyrix closed, and not paused, carry on when it starts.
  Opening Discover sends the day and month, for *On this day*.

## When it goes wrong

| What happens | What the listener gets |
|---|---|
| Connection drops mid-track | The buffered part plays, then `Buffering`, with retries that wait longer each time. After about 30 seconds it stops and says why |
| Offline at the start | "No connection", with Try again. The queue does not move |
| Server ignores `Range` | Plays. The seek bar works once the whole file has arrived |
| Server says to slow down | The wait it asks for is honoured, and shown |
| Item removed since it was saved to a playlist | Playing it says it is no longer available. The row stays |
| The file changes at the source while it plays | It stops and says so. What was fetched is discarded |
| Disk full | The track stops and says so |
| Checksum wrong twice | The download fails. Nothing enters the library |
| Connection drops while saving | Downloads rest and try again by themselves. The page says why |
| Disk full while saving | Downloads pause and say so |
| Auvyrix quits mid-download | Resumes on the next launch, if it was not paused |

## Modules

```
src-tauri/src/stream/
  mod.rs          stream keys, RemoteAsset, and what a source is
  http.rs         bounded requests, pauses a source asks for, and answers remembered
  transfer.rs     ranged HTTP into a cache file, the range map, and the cache's limit
  progressive.rs  ProgressiveSource: what the decoder reads, and Feed: what the engine asks
  opener.rs       opens a stream for the engine, on a worker
  archive.rs      the Internet Archive
  jamendo.rs      Jamendo
  covers.rs       which cached thumbnail belongs to which item
  download.rs     the list of downloads, and the threads that work through it
  naming.rs       what a saved file is called
  saved.rs        the two tables
  convert/        lossless files into others
    mod.rs        what can become what, and the comparison afterwards
    alac.rs       the ALAC encoder
    encoder.rs    Windows' encoders for AAC and MP3
    mp4.rs  mp3.rs  the files around the packets, and the marks for gapless playback
  testing.rs  playback_tests.rs  download_tests.rs
                  the bad server, the engine fed from it, and saving from it
  fixtures/       real answers, cut down

  planned:  radio.rs  podcast.rs  subsonic.rs  dlna.rs
```

7a added no dependency. 7b added `sha1` (MIT or Apache-2.0) for the checksums. An XML parser comes with
7d, to be checked against GPL-3.0 when it is added. 7c added none. The HTTP client is `ureq`, which is already here. Media
Foundation and Credential Manager are features of the `windows` crate, which is too.

## Stages

Each ends with something that runs. The *done when* lines are in the
[roadmap](roadmap.md#phase-7--streaming).

| Stage | What |
|---|---|
| 7a | The transfer, the engine's half, and Internet Archive search and playback. **Built** |
| 7b | Saving a track or an album, and the Downloads page. **Built** |
| 7c | Conversion while saving. **Built** |
| 7d | Radio and podcasts |
| 7e | [Jamendo](jamendo.md) (**built**), the user's own servers, DLNA |

7a was first because it carried the risk. If the engine could not be fed from a network without the
transport freezing, nothing after it would matter.

## Testing

No test uses the internet. A small HTTP server inside the test process plays the part of a bad one:
it stalls, drops the connection, ignores `Range`, lies about the length and changes the file halfway.

- **The null test, once more.** A FLAC fed through `ProgressiveSource` from that server, with the
  connection dropped three times on the way, renders identically to the same file read from disk.
- **The transport during a stall.** With the server silent, before the first byte and in the middle
  of a track, Pause, Play, Stop and volume each take effect within 250 ms. This is the test for the
  rule about the engine thread.
- **Seeking** to a part not yet fetched, and back, to the right sample.
- **A stall** loses no sample and adds none, and a crossfade whose second half stalls still overlaps.
- **Failure** keeps the track and the reason, does not read as an ending, and Play resumes from there.
- **Asking less.** The same item twice sends one request, and a wait the server asks for is kept.
- **Resuming** from the map, a file that changed, eviction, and a refusal to leave HTTPS.
- **Saving while it plays.** An album is saved with its first track open for playback and the connection
  going silent on the way. Every byte is sent once, the listener's samples are untouched, and the saved
  file decodes to the same ones after tagging.
- **Saving when it goes wrong**: damaged once and twice, paused, restarted, disconnected, removed
  halfway, a name that is taken, names that try to leave the folder, and a stream-only item.
- **Converting.** ALAC of every depth decodes to the samples of its source, including sixty files made
  of silence, noise, clicks and square waves in pieces of any length. AAC and MP3 have the length of
  their source, are close to it from the first 512 samples to the last, and stay in place after a seek.
  A file one frame short or one bit off is found out. On a machine without Windows' encoders the AAC
  and MP3 tests skip themselves and say so.
- **Converting while saving.** An album with a FLAC and an MP3 is saved as M4A lossless: the FLAC is
  converted, keeps the tags its uploader wrote, and plays by its stream key. The MP3 stays an MP3.
- **Parsers**, against real responses, including untidy ones: a recording with all its details, one
  with none, one whose `source` runs to a paragraph, and one that is stream-only.

Tried in the running app against the live Archive on 2026-12-22: a FLAC starting, jumping from 0:03
to 7:30 and back, paused in the middle of a jump, and joining the next track; a stream-only concert as
MP3; an album with a cover. On 2026-12-23, saving: a four-track FLAC album saved while its first track
played, each file in the library with its tags, number and cover, and then played from disk by its
stream key. The day before, an album that was half saved when the app was closed carried on at the next
start.

On 2026-12-23, converting: the same four-track album (16 bit, 44.1 kHz) saved as M4A lossless, AAC and
MP3, and one track of each played in Auvyrix. ffmpeg decoded the ALAC files to the samples of the FLACs
and the AAC and MP3 files to their exact length, and found the tags and the cover in all twelve.
Windows' own player opened and played them.

**Not tried yet:** pulling the network cable mid-track, and the bit-perfect badge on a streamed FLAC
through a device that accepts its format. The headless render reports bit-perfect for a stream under
the same conditions as for a file, which is not the same as seeing it light. For saving, a disk that
fills up: the code for it has no test, and nobody has watched it happen. For converting, a listening
test of the AAC and MP3 files, and a 24-bit album from the Archive: 24 bit is covered by the tests only.

## Open questions

- What Jamendo answers to the [three questions](jamendo.md#questions-for-jamendo) its terms leave open.
- Whether the default save format stays Original. M4A lossless was discussed and not chosen.
- Whether HE-AAC stations decode at full bandwidth, at half, or not at all.
