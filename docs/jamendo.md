# Jamendo

**Status: built, not released.** Search, albums, playback and the settings row work. Whether it may be
released as it is depends on what Jamendo answers to [three questions](#questions-for-jamendo). It is
part of stage 7e of the [roadmap](roadmap.md). How streaming works in general is in
[streaming.md](streaming.md); this file is only what Jamendo adds.

[Jamendo](https://www.jamendo.com) is a catalogue of music its artists publish under Creative Commons
licences. It has a documented API, so there is nothing to work around, but the API comes with terms,
and the terms decide more of this design than the code does.

## What the terms and the API say

Read on 2026-12-22 and 2026-12-23, on Jamendo's own pages:

| Finding | Where |
|---|---|
| Every call needs a `client_id`, from a developer account | [Authentication](https://developer.jamendo.com/v3.0/authentication) |
| Credentials are "strictly personal" and may not be disclosed to third parties. One account per person | [Terms](https://devportal.jamendo.com/api_terms_of_use), clause 2 |
| Free for non-commercial use | Terms, 3.3 |
| An application may not be "specifically designed to cache the content" nor offer "an offline access to the content". Caching is allowed as far as reasonably necessary to operate | Terms, 3.3 |
| The artist and Jamendo are credited, with a direct link from each piece of content to its page | Terms, 4.1 |
| The name and logo may not suggest an official application, and the application may not replicate the Jamendo experience | Terms, 3.3 and 4.2 |
| Up to 35,000 requests a month for a non-commercial application | [Developer home page](https://developer.jamendo.com/v3.0) |
| `mp31` (96 kbps), `mp32` (VBR), `ogg` and `flac` can be asked for. `mp31` is the default | [tracks](https://developer.jamendo.com/v3.0/tracks) |
| `client_secret` is for the OAuth2 grant that write and private-data methods use. No read call needs it | [Authentication](https://developer.jamendo.com/v3.0/authentication) |
| `audiodownload_allowed` says whether an application may "propose ... the possibility to download the track" | tracks |

And what the API did when it was asked with a real ID, on 2026-12-23:

| Question | Answer |
|---|---|
| Does the audio address honour `Range`? | Yes, for `flac`, `mp32` and `ogg`: `206`, with `Content-Range` and an `ETag` |
| Is `flac` really served, for every track? | It was for every album tried, which was five. The app does not count on it |
| Where does the audio address redirect to, and how long does it live? | It did not redirect. How long it lives is not known; an album's addresses are used for an hour at most |
| What does a missing item look like? | Success, with no results. The audio address of a missing track is a `404` |
| What does a refused request look like? | HTTP `200`, with a `code` in the body: 5 for a wrong ID, 3 for a bad parameter. Code 11 was seen with the test ID Jamendo publishes. Code 6 has not been seen |
| Does `groupby=album_id` fold all singles into one row? | No. A single is an album of one track, with a number of its own |
| Do audio and pictures count towards the 35,000? | Not known. They are on other hosts |

Two findings changed the plan. `tracks?type=single` finds nothing, and `albums/tracks` opens a single like
any album, so singles need no kind of key of their own. And **a successful answer contains the ID**, in the
address of the next page, so an answer is as secret as a request.

## Three decisions

### Whose ID

One ID for the project, inside the build, does not survive clause 2: Auvyrix is open source, and even
kept out of the repository, an ID in a published program can be read out of it.

| Option | |
|---|---|
| **The listener enters their own ID in the settings** | **Chosen.** Nobody's ID is disclosed, and each has their own 35,000 requests. The cost is a sign-up on Jamendo's developer site, once |
| One ID in every build | Only with Jamendo's written permission. All listeners would share one allowance |
| A server of the project's that adds the ID | Rejected. It would have to be run and paid for, and would see what everybody listens to |

Without an ID nothing is sent to Jamendo, it does not appear in Discover, and the rest of Auvyrix is
unchanged.

### Playing, not saving

`audiodownload_allowed` reads as if saving were fine where the artist agrees. The terms forbid offering
offline access. Until Jamendo says which of them wins, the stricter one does: **a Jamendo album plays and
has no Save**, and the download list refuses its keys. The field is not read either, since nothing would
use it.

If the answer to question 3 is yes, saving would be offered where `audiodownload_allowed` is true, and
would fetch `audiodownload` through the pipeline of 7b. The client secret would still not be needed.

### Nothing kept after playing

The Archive's tracks stay in the stream cache. For Jamendo that would be a store of its content, which is
what the terms rule out. A Jamendo track is in the cache only while it is playing or opened to play next,
and is deleted when it is closed. Playing it again fetches it again. After a crash the file is left without
a note, and the cache deletes it the next time it opens anything.

Small pictures do go through the thumbnail cache, but which one belongs to which album is remembered for
the session only. The library's sweep removes those that no playlist or history row names.

## The ID

- **Where it is.** Windows Credential Manager, as `Auvyrix/jamendo` (`os/credentials.rs`). Not in
  `settings.json`, which is plain text and gets attached to bug reports.
- **How it gets there.** `jamendo_set_id` checks the shape (letters and digits, at most 64), makes one
  small request, and stores the ID only if that worked. If it did not, the one before stays in use.
- **It does not come back.** `jamendo_status` says whether there is one and what was wrong with it last.
  No command returns the ID, so the webview cannot leak it.
- **Logs.** The ID is in the address of every request. Failures are logged by kind, and no address or
  answer is ever logged. The HTTP client logs whole addresses by itself at `debug`, so its log lines are
  dropped whatever `AUVYRIX_LOG` says (`logging` in `lib.rs`).
- **Audio addresses** name the application that asked for them. They are kept in memory for an hour at
  most, and are not logged, stored or put in an exported playlist, which gets the page of the track.
- **The client secret** has no field, and is never asked for, stored or sent.

## Asking

`stream/jamendo.rs`. All requests go to `https://api.jamendo.com/v3.0/`.

| For | Request | Remembered |
|---|---|---|
| Search | `tracks/?search=…&groupby=album_id&type=single albumtrack&limit=50&offset=…` | 5 minutes |
| An album or a single | `albums/tracks/?id=…&audioformat=…&imagesize=600` | an hour |
| *Popular on Jamendo* | `albums/?order=popularity_week` | an hour |
| *New on Jamendo* | `albums/?order=releasedate_desc` | an hour |

Search does not send `order`: any order but the default throws the relevance away. It gives albums, each
with the track that matched. It does not say how many there are, because Jamendo warns that counting them
is slow.

The body is read before the status is believed:

| `code` | What happens |
|---|---|
| 0 | The results are used. None for a known album means it is gone |
| 5 | *Jamendo does not accept this client ID* |
| 6 | Nothing is sent for a minute, then two, doubling to an hour. No waiting time is documented |
| 11 | *Jamendo has suspended this client ID.* Nothing more is sent until it is changed |
| other | *Jamendo could not answer.* The number is logged |

**What it adds up to.** 35,000 a month is about 1,100 a day for one listener. A search is one request, an
album one, the two shelves two an hour at most, and starting a track none when its album was opened within
the hour. A heavy day, say 40 searches, 40 albums, 200 tracks started from old playlists and the home page
open for eight hours, is about 300, not counting audio and pictures.

**Untrusted, like everything else.** Answers are bounded in size and time, and text is bounded and put on
one line. Audio and pictures are only fetched over HTTPS from `jamendo.com` or a host under it. A track
without a Creative Commons licence address, or with its audio anywhere else, is left out.

## Playing

A key is `stream:jamendo/a<album>/<track>`, for example `stream:jamendo/a104336/887202`: digits only, at most
twelve. There is no format in it, because that is a setting and a playlist outlives it. The address of the
file is looked up each time a track is opened.

`streaming.prefer` picks the file: `original` is `flac` and `smaller` is `mp32`. If the FLAC cannot be had,
`mp32` is played. Never `mp31`, which comes when nothing is asked for and is the worst Jamendo has.

Jamendo's pages do not say whether its FLAC is what the artist uploaded. The badge shows codec, rate and
depth, as for any file, and no text claims more.

The engine did not change. Buffering, seeking, gapless, failure and *Try again* do not know whose track it
is.

## What the listener sees

- **Settings → Streaming → Jamendo**: the field for the ID, *Remove*, a button that opens Jamendo's
  developer site, and whether the ID works. The steps are in
  [how to get a Jamendo client ID](jamendo-client-id.md).
- **Discover**, with an ID: a switch between the Internet Archive and Jamendo beside the search field, and
  two shelves on the home page. A search goes to one of them: both at once would spend two requests and
  mix two orders of relevance.
- **An album**: cover, artist, date, licence, tracks, *From Jamendo*, and *Open at Jamendo*. The licence is
  shown when it is the same for every track. The section on how a recording was made is left out, since
  Jamendo has no such details.
- **A track**: its information in the player says *From Jamendo* and has *Open at Jamendo*. The name is
  plain text; no logo and none of their colours.
- **Without the ID again**: Jamendo leaves Discover at once. A track that is playing goes on. Rows in
  playlists stay, and say why they do not play.

## Tests

Against real answers, cut down and with the ID taken out, from the server inside the test process that
plays a bad one:

- Two FLACs resolved through this code and played in a row come out sample for sample, with no gap and
  nothing left in the cache; the one opened to play next is not deleted under the engine
- Every row of the table of codes. Codes 6 and 11 use the answer to a wrong ID with another number in it
- After every kind of failure, the ID is in no log, no error and no answer to the webview
- An ID is stored only after it worked; hostile keys and addresses; a single; a missing FLAC; a missing
  picture

Tried against Jamendo itself on 2026-12-23, with a real ID and the code without its window: an ID accepted
and a wrong one refused, search, both shelves, pictures, an album that does not exist, a FLAC and an MP3
opened two minutes in, and an album going on to its next track. The ID was in none of the 2,941 log lines
at the most talkative setting, and in six when the HTTP client's own lines were let through. Opening the
FLAC two minutes in took six seconds, and the MP3 two.

The screens were looked at in a browser with made-up answers behind them, in both themes and all three
skins.

**Not tried yet**, because it takes the running app and somebody listening: entering the ID in the
settings and finding it there after a restart, the join between two tracks by ear, an unplugged network,
removing the ID while a track plays, and all of it from the keyboard.

## Questions for Jamendo

To be sent to `api@jamendo.com`. **Not sent yet.** Each choice above is the stricter one, so the answers can
only loosen things, but releasing this should wait for the first.

> Auvyrix is a free, open-source (GPL-3.0) music player for Windows. It searches Jamendo and streams
> from it, credits the artist and Jamendo, and links each track to its page. Before releasing this we
> would like to be sure of three things.
>
> 1. An ID inside an open-source program is public. Is it right for each listener to register and enter
>    their own ID for use in Auvyrix, or would you permit one to be shipped with the program?
> 2. While a track plays it is buffered in a temporary file, deleted when the track is closed. Is that
>    within "reasonably necessary"?
> 3. May a listener save a track whose `audiodownload_allowed` is true, or does clause 3.3 exclude
>    that? The tracks API exposes an `audiodownload` address for those tracks, and describes
>    `audiodownload_allowed` as allowing an application to offer the download.

## Not included

- **Signing in as a Jamendo user**, favourites and reviews. That is the write API, and needs OAuth.
- **Saving**, unless question 3 is answered with a yes.
- **Jamendo's radios, playlists, genre pages and charts.** The terms do not want their site rebuilt.
- **Commercial use.** The free terms do not cover it. Anyone selling a build of Auvyrix, which the GPL
  allows, has to come to their own agreement with Jamendo.

If Jamendo ends the access, its terms want its content and every reference to it removed. That is
`stream/jamendo.rs`, its entry in `SourceId`, three commands, the settings row and two shelves.
