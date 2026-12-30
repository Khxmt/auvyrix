# Auvyrix settings

The Rust side owns the settings file. The webview never reads or writes it — it calls
`get_settings` and `set_ui_settings` and renders what comes back. This is the same rule that
governs playback state, applied to configuration: the frontend holds a copy, not the truth.

## Where it lives

```
%APPDATA%\dev.auvyrix.player\settings.json
```

Resolved at runtime through `app.path().app_config_dir()`, never hard-coded. The directory is
created on first write.

## Shape

```json
{
  "version": 1,
  "general": {
    "language": "en-US",
    "region": null,
    "time_zone": null,
    "nickname": "",
    "setup_done": false,
    "hints_done": false
  },
  "ui": {
    "skin": "aurora",
    "theme": "dark",
    "density": "comfortable",
    "settings_view": "grid",
    "motion": "full",
    "gradient": "soft",
    "transparency": "off",
    "art_backdrop": "blend",
    "player_art": "cover",
    "art_cover_bg": false,
    "art_hide_carousel": false,
    "seek_style": "default",
    "footer_art_disc": false,
    "player_queue_pane": false,
    "queue_pane_placement": "under",
    "icon_colors": false,
    "pulse_breath_off": false,
    "side_meter_off": false,
    "accent": null,
    "led_eq": null,
    "led_tone": null,
    "led_limiter": null,
    "led_crossfade": null,
    "led_sound": null
  },
  "audio": {
    "device_id": null,
    "exclusive": false,
    "buffer_ms": 20,
    "bit_perfect": false
  },
  "library": {
    "last_folder": "C:\Users\you\Music",
    "folders": ["C:\Users\you\Music"]
  },
  "window": {
    "close_action": "tray",
    "mini_mode": "square-md",
    "mini_x": null,
    "mini_y": null
  },
  "lyrics": {
    "show_by_default": false,
    "highlight": true,
    "scan_embedded": true,
    "scan_sidecar": true,
    "prefer_embedded": true,
    "auto_search": true,
    "embed_fetched": true,
    "font_size": "medium"
  },
  "streaming": {
    "show_discover": true,
    "show_radio": false,
    "show_podcasts": false,
    "show_servers": false,
    "prefer": "original",
    "cache_limit_mb": 2048,
    "download_folder": "",
    "save_format": "original"
  },
  "visualizer": {
    "player": false,
    "mini": false,
    "preset": null,
    "cycle": "random",
    "cycle_seconds": 30,
    "blend_seconds": 3,
    "change_on_track": true,
    "sensitivity_pct": 100,
    "dim_pct": 35,
    "quality": "medium",
    "fps": 60,
    "hide_art": false
  },
  "background": {
    "mode": "gradient",
    "gradient": "accent",
    "color_a": null,
    "color_b": null,
    "strength_pct": 30,
    "change": "day",
    "fade_pct": 75,
    "blur_px": 4
  },
  "heroes": {
    "show": true,
    "online": true
  },
  "dsp": {
    "enabled": true,
    "eq_enabled": false,
    "preamp_db": 0.0,
    "bands_db": [0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    "eq_mode": "graphic",
    "bands_freq_hz": [31, 62, 125, 250, 500, 1000, 2000, 4000, 8000, 16000],
    "bands_q": [1.41, 1.41, 1.41, 1.41, 1.41, 1.41, 1.41, 1.41, 1.41, 1.41],
    "tone_enabled": false,
    "bass_db": 0.0,
    "treble_db": 0.0,
    "limiter": false,
    "balance": 0.0,
    "stereo_expand": 0.0,
    "tempo": 1.0,
    "crossfade_ms": 0,
    "replay_gain_mode": "off",
    "replay_gain_preamp_db": 0.0,
    "replay_gain_prevent_clipping": true
  },
  "playback": {
    "repeat": "off",
    "shuffle": false
  }
}
```

| Field | Values | Default |
|---|---|---|
| `general.language` | `en-US`, `fil` | `en-US` |
| `general.region` | two-letter ISO 3166 country code, or `null` to follow Windows | `null` |
| `general.time_zone` | IANA zone name, or `null` to follow Windows | `null` |
| `general.nickname` | up to 32 characters, or empty for no name | empty |
| `general.setup_done` | `true`, `false` | `false` |
| `general.hints_done` | `true`, `false` | `false` |
| `ui.skin` | `aurora`, `deck`, `mono` | `aurora` |
| `ui.theme` | `dark`, `light`, `system` | `dark` |
| `ui.density` | `comfortable`, `compact` | `comfortable` |
| `ui.settings_view` | `grid`, `list` | `grid` |
| `ui.motion` | `full`, `reduced` | `full` |
| `ui.gradient` | `off`, `soft`, `vivid` | `soft` |
| `ui.transparency` | `off`, `subtle`, `strong` | `off` |
| `ui.art_backdrop` | `blend`, `default` | `blend` |
| `ui.player_art` | `cover`, `cd` | `cover` |
| `ui.art_cover_bg` | `true`, `false` | `false` |
| `ui.art_hide_carousel` | `true`, `false` | `false` |
| `ui.seek_style` | `default`, `line`, `pulse`, `wave`, `capsule`, `segments` | `default` |
| `ui.footer_art_disc` | `true`, `false` | `false` |
| `ui.player_queue_pane` | `true`, `false` | `false` |
| `ui.queue_pane_placement` | `under`, `side` | `under` |
| `ui.icon_colors` | `true`, `false` | `false` |
| `ui.pulse_breath_off` | `true`, `false` | `false` |
| `ui.side_meter_off` | `true`, `false` | `false` |
| `ui.accent` | `#rrggbb`, or `null` for the theme's accent | `null` |
| `ui.led_eq` | `#rrggbb`, or `null` for the shipped colour | `null` |
| `ui.led_tone` | `#rrggbb`, or `null` for the shipped colour | `null` |
| `ui.led_limiter` | `#rrggbb`, or `null` for the shipped colour | `null` |
| `ui.led_crossfade` | `#rrggbb`, or `null` for the shipped colour | `null` |
| `ui.led_sound` | `#rrggbb`, or `null` for the shipped colour | `null` |
| `audio.device_id` | WASAPI endpoint ID, or `null` for the system default | `null` |
| `audio.exclusive` | `true`, `false` | `false` |
| `audio.buffer_ms` | 5–1000, clamped on load | `20` |
| `audio.bit_perfect` | `true`, `false` | `false` |
| `library.last_folder` | any path, or `null` | `null` |
| `library.folders` | up to 64 paths, deduplicated | `[]` |
| `window.close_action` | `tray`, `quit` | `tray` |
| `window.mini_mode` | `square-sm`, `square-md`, `footer`, `footer-sm` | `square-md` |
| `window.mini_x` | screen x of the mini window, or `null` | `null` |
| `window.mini_y` | screen y of the mini window, or `null` | `null` |
| `lyrics.show_by_default` | `true`, `false` | `false` |
| `lyrics.highlight` | `true`, `false` | `true` |
| `lyrics.scan_embedded` | `true`, `false` | `true` |
| `lyrics.scan_sidecar` | `true`, `false` | `true` |
| `lyrics.prefer_embedded` | `true`, `false` | `true` |
| `lyrics.auto_search` | `true`, `false` | `true` |
| `lyrics.embed_fetched` | `true`, `false` | `true` |
| `lyrics.font_size` | `small`, `medium`, `large` | `medium` |
| `streaming.show_discover` | `true`, `false` | `true` |
| `streaming.show_radio` | `true`, `false` | `false` |
| `streaming.show_podcasts` | `true`, `false` | `false` |
| `streaming.show_servers` | `true`, `false` | `false` |
| `streaming.prefer` | `original`, `smaller` | `original` |
| `streaming.cache_limit_mb` | `256` to `65536` | `2048` |
| `streaming.download_folder` | an absolute path, or empty for `Auvyrix` in the user's Music folder | empty |
| `streaming.save_format` | `original`, `alac`, `aac` or `mp3` | `original` |
| `visualizer.player`, `visualizer.mini` | `true`, `false` | `false` |
| `visualizer.preset` | id from `src/lib/visualizer/presets.json`, or `null` for the first | `null` |
| `visualizer.cycle` | `off`, `order`, `random` | `random` |
| `visualizer.cycle_seconds` | 10–300 | `30` |
| `visualizer.blend_seconds` | 0–10 | `3` |
| `visualizer.change_on_track` | `true`, `false` | `true` |
| `visualizer.sensitivity_pct` | 25–300 | `100` |
| `visualizer.dim_pct` | 0–80 | `35` |
| `visualizer.quality` | `low`, `medium`, `high` | `medium` |
| `visualizer.fps` | `30`, `60` | `60` |
| `visualizer.hide_art` | `true`, `false` | `false` |
| `background.mode` | `off`, `gradient`, `wallpaper` | `gradient` |
| `background.gradient` | `accent`, `ocean`, `sunset`, `forest`, `violet`, `custom` | `accent` |
| `background.color_a`, `background.color_b` | `#rrggbb`, or `null` for the accent's | `null` |
| `background.strength_pct` | 10–60 | `30` |
| `background.change` | `launch`, `hour`, `day`, `manual` | `day` |
| `background.fade_pct` | 50–95 | `75` |
| `background.blur_px` | 0–40 | `4` |
| `heroes.show` | `true`, `false` | `true` |
| `heroes.online` | `true`, `false` | `true` |
| `playback.repeat` | `off`, `all`, `one` | `off` |
| `playback.shuffle` | `true`, `false` | `false` |

`playback` is the queue's repeat and shuffle modes. They are preferences rather than list state —
the queue's contents are session state and start empty — so the modes persist while the list
does not. The queue is seeded from this section at startup and writes back through
`queue_set_repeat` / `queue_set_shuffle`, and through `queue_play_list` when a library shuffle turns
shuffle on; an unknown repeat spelling loads as `off` rather than
failing the file, the same lenient rule every enum field here follows.

`last_folder` is the directory the Folders view reopens on launch. `folders` are the roots the
library scanner indexes and watches. Neither is validated on load: a folder can be renamed,
deleted or unplugged between runs, and the view treats a failed open as an empty list rather
than an error, while a missing root simply contributes no files to the next scan.

`folders` carries more weight than the rest of the file: it is also the webview's filesystem
allowlist. `assetProtocol.scope` is empty in `tauri.conf.json`, and `lib.rs` widens it at
startup to the artwork cache, the wallpaper and banner photo caches and exactly these paths. Adding a folder in the settings screen
is therefore a grant of read access under it, which is why the list is explicit rather than
inferred from whatever has been played.

The Library page adds folders one per line or through the shell picker; both go through
`library_add_folders`, which persists the batch, grants access under the survivors, and starts
one scan over the whole list. A folder already covered — by a configured root, by an earlier
line in the same batch, or by the 64-folder cap — is reported back as skipped with its reason
rather than failing the batch. Every scan walks each root's subfolders recursively, skips
videos (by extension, and for MP4 containers by the track the file itself declares), and
reports a live phase, counters, the current path, and a bounded log tail through
`library_scan_progress`; see [`ipc.md`](ipc.md).

`ui.accent` is the one value in this file the user types rather than picks from a list, so it is
the one that is *validated* rather than merely decoded. `UiSettings::sanitized` accepts `#`
followed by exactly six ASCII hex digits, lowercases it, and drops anything else to `null` — the
same field-level recovery `buffer_ms` gets from clamping. It matters more here: an unknown enum
reaches the DOM as a `data-` attribute that simply matches no rule, while the accent reaches it
as a *value*, where a hand-edited string lands inside a `color-mix()` and silently voids every
rule that uses it.

`ui.transparency` is a request, not a result. Mica needs Windows 11 and Acrylic needs 1809, so the
compositor can refuse it; `window_effect_status` reports what was actually applied and the screen
shows that. The same rule as the bit-perfect badge — the UI never claims a capability it only
asked for.

`ui.art_backdrop` spells the plain presentation `default`, matching the label on the screen. Note
that it is deliberately *not* the serde default: the player ships with the blurred bleed, and a
settings file written before this field existed must keep it.

`ui.art_cover_bg` is the stronger presentation of the same thing. Where `blend` gives the player one
blurred wash of the cover, this gives it three bands down the screen: the cover itself, unblurred
and edge-to-edge behind the artwork; a fade out of it across the band where the title sits; and
below that the cover's own colours alone, carrying the transport. It is two copies of one decoded
image — a sharp one under a static mask over a heavily blurred one — so the whole background
composites once. The now-playing bar takes the same colours, blurred past recognition because at
86px tall the cover crops to a band across its middle anyway.

It reaches the window, not the player: the shell mounts it behind everything and the title bar and
the nav rail wear a scrim of the window backing instead of painting it, so the art runs edge to
edge with no dark frame down two sides. That is also why the player goes transparent and the
screen behind it fades out while it is up — with nothing opaque between the art and the window's
corners, a track list would otherwise show through the artwork.

The two keys are one choice in two parts — `art_backdrop` is whether the cover reaches the
background at all, this is how far it goes — so it does nothing while `art_backdrop` is `default`.
Off by default, unlike the backdrop: it tints two surfaces at once from whatever is playing, which
is a strong look to hand someone who did not ask for it.

`ui.art_hide_carousel` drops the player's row of covers, leaving the background to be the artwork.
It is named for hiding rather than showing so that an absent field means the shipped behaviour, as
every other key here does. It needs `art_cover_bg`, and is ignored without it: a player with
neither the carousel nor a cover behind it would have no artwork on the screen at all. The pager
keeps its space in the layout when hidden, so the controls stay where they were, and it keeps its
drag, so the background still changes track under the pointer.

`ui.player_art` is what the full-screen player's artwork is drawn as, and is independent of
`art_backdrop`, which is what is behind it. `cover` is the flat cover. `cd` is a CD case: the track
playing stands ajar with the whole cover on its lid and the disc half out behind it, and the tracks
either side are cases still shut. The disc turns while the track plays and stops where it was on
pause — paused, not removed — and carries the same hand-written reduced-motion rules as
`footer_art_disc`. Only what is drawn inside each cover's box changes, so the carousel, its drag and
`art_hide_carousel` behave the same with either.

`ui.seek_style` is presentation only — all six are the same control, with the same drag, the same
keyboard and the same ARIA. `default`, `line`, `pulse` and `segments` keep the handle hidden until
the pointer is over the bar or the bar is being dragged; `wave` always shows it, and `capsule` has
none. `default` is the rail with a round handle. `line` swaps that handle
for a thin marker standing across the rail. `pulse` draws the played part as an ECG trace that
scrolls one beat per cycle while the track plays and freezes when it pauses; its duration cannot be
a motion token, since a token collapsed to 1ms would spin it rather than stop it, so it honours
`prefers-reduced-motion` and `data-motion="reduced"` with rules of its own. Its beats are not a
tiling: fourteen different ones are generated from a fixed seed and drawn twice, and the scroll
travels exactly one of those periods, which is how an irregular trace still loops without a seam.
`wave` draws the played part as a travelling wave, with a marker standing in a gap between it and
the rail; it flattens to a line when the track pauses and while it is being dragged, and follows the
same reduced-motion rules as `pulse`. `capsule` is a bar twice the skin's rail height whose fill edge
is the position, and which grows under the pointer. `segments` shows the default rail and fill
through a row of slots, so the tick the position is inside is lit part-way. None of them is a
waveform: the shapes are decoration, and say nothing about the audio beyond how far in it is.

`ui.footer_art_disc` draws the now-playing bar's cover as a disc that turns while the track plays
and stops where it was when it pauses — paused, not removed, so it picks the turn back up rather
than snapping to the top. The turning element is inside the one the shared-element transition
measures, because the bounding box of a rotating square changes size as it goes round. It carries
the same hand-written reduced-motion rules as the pulse seek bar, for the same reason.

`ui.player_queue_pane` gives the full-screen player a collapsible listing of the queue — title,
artist, album, year and length, as text in columns under the artwork, with the playing row marked
and a click on any row playing it. Off ships, because a deck is for the track playing and a list
of the next forty is something you ask for. Off also takes the key out of the player's header:
this field decides whether the deck has a list in it at all, not whether that list is open.
Whether an offered pane *is* open is session state and is deliberately not stored
(`src/lib/views/PlayerView.svelte`), the same way the equaliser and sound modals' is not; `Q` toggles it while
the player is up. The pane is text only — no artwork, no row controls — so its height goes on
rows; editing the queue is still the Queue screen's job. Where it sits is
`ui.queue_pane_placement`, below. Album and year are fetched from the
library by path through `library_tracks_by_paths`, since a queue row never carried them, and a
file the scanner has never seen leaves those two cells empty.

`ui.queue_pane_placement` says where that pane sits. `under` is the band across the deck, between
the artwork and the title, where the pane shipped. `side` stands it on end down the left edge of
the player: the player fills `<main>`, so the column is flush against the nav rail with nothing
between them. The docked pane is out of flow and the deck gives it room with `padding-left` rather
than being overlapped — the artwork keeps its full drag area and no cover is ever half-hidden
behind a list. Its width and that padding read the same custom property, because a dock whose
width and whose reserved space disagree either overlaps the art or leaves a gap beside it. The
padding is not animated: it is layout, which is the one thing WebView2 cannot animate at 60 fps
(`docs/ui-skins.md`), so the pane fades and slides in on `transform` and `opacity` while the deck
simply steps aside.

Which columns a pane shows is the pane's own business, not the window's: `QueuePane.svelte` is an
inline-size container and drops year below 400px of *its own* width, then album below 330px. That
is what lets one component serve both placements — the same listing is 1100px wide in the band and
300 standing against the rail — and it fixes the case the side placement makes common, a wide
window with a narrow pane in it. Below 820px of window the dock would leave the artwork a strip, so
the pane lies back under the artwork until there is room again; the stored choice is untouched,
the same way reduced motion does not rewrite `ui.motion`.

`ui.pulse_breath_off` stops the brand mark breathing. The mark is the pulse glyph in the title
bar beside the wordmark and on the player's deck beside the source, and lit is how it ships — it
fades up and down while cycling six hues, like an RGB LED. Named for the off state so that an
absent field means the shipped behaviour, the way `art_hide_carousel` is. The cycle is built as one
glyph drawn once per hue and cross-faded (`src/lib/PulseMark.svelte`), so nothing but `opacity`
ever moves: an animated `color`, a `hue-rotate()` filter or a moving gradient would repaint the
glyph every frame, which is the thing `docs/ui-skins.md` forbids. The stack is ordered so an opaque
layer always sits under the one fading in, which is what keeps the brightness the eye reads the
breath's alone. Reduced motion stops it whatever is stored here — both the OS preference and
`ui.motion` — and there is no forcing it back on, the same rule the duration tokens follow.

`ui.icon_colors` gives each icon in the nav rail and on the Settings screens a colour of its own
instead of the colour of the text beside it. The colour is not random per render: the hue is a
hash of the icon's name (`src/lib/icons/colors.ts`), so an icon keeps its colour between renders,
skins and runs — a hue drawn fresh each time would flicker as the rail re-rendered and two screens
would disagree about what colour Albums is. Only the hue comes from the name; lightness and chroma
are `--icon-tint-l` and `--icon-tint-c`, theme tokens the light theme restates, which is what keeps
every hue the hash can land on readable on the surface it sits on. Off by default: the shipped rail
is monochrome but for the accent.

`ui.side_meter_off` takes the left and right level meter off the full-screen player, where it stands
under the Equaliser and Sound keys. Named for the off state, like `ui.pulse_breath_off`, so a file
written before the meter existed gets it. The switch is at the foot of the DSP page and of the Sound
modal. It decides only whether the meter is drawn: the engine measures its output either way, and
measuring only reads.

`ui.led_eq`, `ui.led_tone`, `ui.led_limiter` and `ui.led_crossfade` are the colours of the four
indicator lamps on the DSP panel — the small LEDs beside the equaliser, tone and limiter switches
and the crossfade heading. Two more are set into the player's surface, visible with both modals
shut: the equaliser's second lamp under its key, in the same colour, and one under the Sound key
with a colour of its own, `ui.led_sound`. That one is lit while anything behind the key is switched
in — ReplayGain, tone, limiter, balance, width, tempo or crossfade. Each colour is `#rrggbb` or
`null` for the shipped one (green, blue, amber, violet, cyan), and each goes through the same
six-hex-digit validation as the accent, on both sides, for the same reason: the webview writes it
into a `color-mix()` as a *value*, where a hand-edited string would void every rule using it.

They live in `ui` rather than in `dsp` deliberately. A lamp reports what the chain has switched
on; its hue changes nothing about the audio, and a colour pick has no business travelling down
the write path that rebuilds filter coefficients and goes to the engine. The colours are picked
on the DSP page all the same, next to the switches they report, because that is where someone
looking at a lamp is.

Five colours rather than one accent: a set of lamps in one colour is a row of identical dots, and the
point of a lamp beside a switch is knowing which switch it belongs to without reading the label.

`general` is what the setup page asks for: the language, where the clock is, and what the greeting
calls the listener. `setup_done` and `hints_done` are absent from a file written before the section
existed, so they read as `false`, and someone who already had Auvyrix sees the setup page once too.
Nothing else in their file changes. The pickers on that page write as they are clicked, so skipping
it keeps a language or a country already picked there.

`general.region` decides whether the clock says 6:00 PM or 18:00, and `general.time_zone` what time
it is. Rust checks only their shape. The webview has the zone data, so it finds out whether a zone
exists and falls back to the computer's own for one it does not know. `null` is not the same as the
country Windows is in today: it keeps following Windows on a laptop that travels.

`general` is written by `set_general_settings`, which also puts the tray menu into the language, as
that is the only text Rust draws.

`window` is its own section rather than four more `ui` fields, for two reasons. `close_action`
is behaviour, not appearance — it decides whether the app keeps running, which is a different
kind of question from what colour it is. And `set_ui_settings` carries an OS side effect: it
re-applies Mica or Acrylic to the calling window and returns what the compositor granted. A
write of a mini-player size has no business asking Windows for a backdrop, so it goes through
`set_window_settings`, which only saves. Adding a section does **not** bump `version`; see
[Versioning](#versioning).

`window.close_action` is a request the tray has to be able to honour. If no icon could be put in
the notification area, closing quits whatever this says, and the settings screen reports that
instead of offering the choice — the same rule as `ui.transparency`. Hiding the last window with
no icon to bring it back leaves a process the user can hear and cannot reach, which is worse
than a close button that closes.

`window.mini_mode` names a size; the pixels live in `os::window::mini_size` and in the mode's
CSS. The two are separate on purpose: a size may be tuned, and tuning it must not change what is
in anyone's settings file. Both the title bar's menu and the tray's submenu write this field, so
each shows the size the other last chose.

`window.mini_x` / `mini_y` are the only values in this file the **webview does not own**. Rust
writes them when the mini window is hidden — on the way back to the full window, on the way to
the tray, and on quit — rather than on every `Moved` event, because the file is rewritten
atomically on each save and a drag across the screen would otherwise rewrite it a few hundred
times. The settings screen echoes back whatever it loaded, so a write from there cannot forget a
position the user has just dragged to.

They are also the one field validated against the *world* rather than against a range. A stored
position is dropped when it lands on no currently attached monitor: restored to coordinates
nothing draws, a borderless always-on-top window is running, invisible, and impossible to drag
back. The check runs in `os::window` at placement time rather than in `settings::load`, which is
deliberately pure and has no app handle to ask about monitors — and the monitors can change
between launch and the moment the window opens. An empty monitor list means enumeration failed,
which is not evidence the position is bad, so the position is kept.

`lyrics` is its own section for the same reason `window` is: most of it is behaviour — which
sources a scan may read — rather than appearance, and a write of it has no business re-applying
the window effect, so it goes through `set_lyrics_settings`, which only saves. The booleans that
are on by default (`highlight`, both scans, `prefer_embedded`) carry an explicit serde default
rather than a derived one, because a derived `false` would make a pre-`lyrics` file mean
"scanning off". `font_size` decodes leniently like the other enums.

The scan itself (`lyrics_scan`, `library::lyrics`) consults two sources per the flags: the audio
file's embedded tag — USLT in MP3, `©lyr` in M4A/MP4, `LYRICS`/`UNSYNCEDLYRICS` in FLAC and Ogg,
any format lofty can parse — and a `<stem>.lrc` sidecar beside the file. Embedded text written
as LRC parses as synced (per-word `<mm:ss.xx>` tags too); plain text stays plain. ID3v2's binary
SYLT frame is not read (lofty stores it unparsed), so synced MP3 lyrics arrive as LRC-in-USLT or
as a sidecar, which is how taggers write them. Both sources are read bounded (1 MiB, 5000
lines), and "no lyrics" is a result, not an error.

When a track has no local lyrics, `auto_search` looks it up on LRCLIB (`lyrics_fetch_and_embed`):
`/api/get` by title/artist/album/duration first (the server only answers within ±2 s of the
duration), `/api/search` behind it with candidates scored locally — title and artist must match
and the durations must agree before anything is believed, because a wrong lyric written into a
file is worse than none. That sends the track's title, artist, album and duration to lrclib.net;
the settings screen says so next to the switch. Responses are read bounded (512 KiB) with a
timeout, a 429 honours `Retry-After`, and an instrumental record is an answer, not a failure.

`embed_fetched` writes found lyrics into the file's tags (a fresh `.lrc` sidecar when the
container takes no lyrics tag; an existing sidecar is never overwritten). The write is deferred
while that file is loaded for playback — rewriting a tag header under the streaming decoder would
shift the audio bytes it is reading — so the fetched lyrics show and sync immediately, and the
state pump flushes the queue when the engine moves to another track or stops. Sync itself follows
the engine's heard position; between its ~60 Hz snapshots the viewer runs a frame clock anchored
to the last snapshot, so lines and words change at their stamped seconds.

`streaming` is its own section rather than more `ui` fields for the same reason `window` is: it is
behaviour and not appearance, and it is written through its own setter with no window effect to
re-apply. The `show_` switches choose which pages the sidebar has. Discover works and is on. Radio,
Podcasts and Servers are placeholder screens for later stages of phase 7, so they default to `false`,
and showing one changes visibility only. `prefer` is which file to *play* when a source has several of
a track, and applies to albums opened after it is changed. A Jamendo track does not name a file in its key, so
there it applies to every track opened from then on. `cache_limit_mb` is how much played audio
is kept on disk (none of it from Jamendo), clamped on load and on arrival. `download_folder` is where saved tracks go. It joins the
library's folders with the first track saved in it, and a path that is not absolute is dropped. `save_format` is what the
Save button of a track converts to, and what the menu of an album has marked. It applies to lossless
files only; anything else is saved as it is. Neither the section nor its later fields bumped
`version`: a file without one loads with its default.

The Jamendo ID is not in this section, and neither will a server's password be. They go to Windows
Credential Manager; this file is plain text. The field under Settings → Streaming → Jamendo takes only the
listener's `client_id`; the developer portal's client secret is never requested or stored. See [streaming.md](streaming.md) and [how to get a Jamendo client ID](jamendo-client-id.md).

`visualizer` is the MilkDrop visualiser, with a switch for each place it can be. Numbers out of
range are clamped on load and on arrival. A `preset` that is not a short slug is dropped, and one
the pack no longer has shows the first instead — the pack is the webview's, so Rust stores the id
without judging it. A setting that is on is not a promise: reduced motion, a system without
WebGL 2 and a lost graphics context all keep it off, and its page says which. The mini window reads
the settings again each time it is opened, since it is resized rather than reloaded and would
otherwise not see a change made in the main one. Adding the section does not bump `version`.

`background` is what is behind the library pages: Songs, Albums, Artists, Genres, Folders, Playlists
and Queue. Of its modes only `wallpaper` contacts anyone, which is why `gradient` is what ships. The two colours
count only while `gradient` is `custom`. `change` is when a new photo is fetched without being asked
for, and `fade_pct` stops at 50 because track lists are read on top of it. It is a section of its own,
not part of `ui`, because writing `ui` applies the window effect and a slider writes often. The photo
and its credit are not settings; they are in the cache. Adding the section does not bump `version`.

`heroes` is the banner over the Artists and Genres lists. While `online` is on, the name of the
featured artist goes to Wikidata, and Wikimedia Commons is asked for their photo or for one of a
concert that suits the featured genre. It ships on, unlike the wallpaper, and the settings page says
what is sent. With `show` off nothing is asked whatever `online` says. Who is featured is not a
setting: it is picked again at every start. Adding the section does not bump `version`.

`dsp` is the DSP chain, and it is the one section whose type lives somewhere else:
`settings::DspSettings` is an alias for `audio::dsp::DspConfig`, where the ranges and the
meaning of each field already have to be written down for the filters. A second declaration
here would be a second place for them to drift.

Its shipped state is **the master switch on and every stage neutral**, which is a bypass by
construction — the samples reach the device untouched and the bit-perfect badge still lights.
On rather than off because the master is an A/B of settings the user has made: shipping it off
would mean every control is dead until a switch nobody knows about is found.

| Field | Range | Notes |
|---|---|---|
| `enabled` | bool | Master. Off, every stage is set neutral — not skipped — so a bypass is a bypass rather than a chain being stepped around. ReplayGain goes with it, though the engine applies that ahead of the chain; the crossfade does not, being between two tracks rather than in the path of either |
| `eq_enabled`, `preamp_db`, `bands_db` | ±12 dB | Ten peaking sections; the preamp runs in front of them |
| `eq_mode` | `graphic`, `parametric` | Graphic puts the sections on the ISO centres 31 Hz – 16 kHz at Q 1.41; parametric uses the stored per-band placement below. Switching modes keeps the stored placement |
| `bands_freq_hz` | 20 … 20000 Hz | Per-band parametric centres. A non-finite entry falls back to that band's graphic centre, not to a bound |
| `bands_q` | 0.2 … 18 | Per-band parametric Q, with the same fallback to 1.41 |
| `tone_enabled`, `bass_db`, `treble_db` | ±12 dB | A low shelf at 120 Hz and a high shelf at 6 kHz |
| `limiter` | bool | Feed-forward peak limiter holding 0.97, one gain across the frame |
| `balance` | -1 … 1 | Cuts one side, never lifts the other |
| `stereo_expand` | 0 … 1 | Mid/side; anything centred is left exactly where it is |
| `tempo` | 0.5 … 2.0 | WSOLA time-stretch — speed without pitch |
| `crossfade_ms` | 0, or 200 … 12000 | 0 is off; a nonzero value is clamped into the range |
| `replay_gain_mode` | `off`, `track`, `album` | Which of the file's declared gains to apply. Off ships: a whole-decibel level change is a choice, not a surprise |
| `replay_gain_preamp_db` | ±12 dB | Offset on top of the declared gain; only applied together with one — an untagged file gets no gain at all |
| `replay_gain_prevent_clipping` | bool | Cap the applied gain at `1/peak` for the mode in use, so a correction cannot drive the declared peak past full scale |

Sanitised on the way in from the file **and** on the way in from the webview, because a
hand-edited gain of 400 dB and a buggy slider are the same problem: a non-finite number reaching
a filter coefficient is silence that no amount of restarting fixes.

Written through `set_dsp_settings`, which is its own command for a reason the other sections do
not have: these change *while a control is being dragged*, dozens of times a second. The handler
drops a write that changes nothing, the store batches to one send per 50 ms with the leading
edge sent immediately, and the engine applies the change inside the running stream — no reopen,
no flush, filter coefficients ramping over about 20 ms so a dragged fader is heard moving rather
than clicking its way across. The stored chain is also sent to the engine once at startup
(`lib.rs`): nothing on the audio path would otherwise ask for it, and an equaliser set last
session would sit in the file doing nothing.

Anything engaged takes the stream off the bit-perfect path, and the engine says so by itself —
`dsp::DspChain::is_bypass` is one of the conditions in `bit_perfect_blockers`, and it reports
false while a filter is still *ramping* back to flat as well as while one is engaged.
ReplayGain's stage (applied by the engine ahead of the chain, so each side of a crossfade
carries its own track's gain) joins that condition with the same settled-and-neutral rule.

`audio.buffer_ms` is the exclusive-mode device period. Shared mode ignores it — there the
Windows mixer owns the period. An out-of-range value is clamped rather than rejected, the
same field-level recovery the appearance enums get.

`audio.bit_perfect` overrides `audio.exclusive` and the whole `dsp` section while it is on, and
writes to neither, so both are as they were when it goes off. It also puts the volume slider on the
output device; [architecture.md](architecture.md#bit-perfect-mode) has the details. Adding it did not
bump `version`.

Each is a typed enum in `src-tauri/src/settings.rs`, not a string. A value the Rust side does
not recognise never reaches the DOM as an unknown `data-skin`, where it would silently fall
back to unstyled defaults with nothing in the log to explain it.

## A bad settings file must not brick the app

A missing settings file logs at `debug` and returns `Settings::default()`. An unreadable or
invalid file logs at `warn` and returns the default. Startup continues either way. An unknown
enum value does neither silently discarding the file nor defaulting everything: that one
field falls back to its own default and the rest of the file survives.

The reason is concrete: the alternative is an app that will not launch because of a preferences
file, and a user with no way to fix it short of finding `%APPDATA%` themselves. A wrong skin is
recoverable in two clicks; a window that never opens is not.

Field-level recovery works the same way. Every field carries `#[serde(default)]`, so a file
written by an older build that lacks `ui.motion` loads with `motion: full` rather than failing
the whole parse and discarding the skin and theme the user did choose.

## Writes are atomic

`settings::save` writes `settings.json.tmp` and renames it over `settings.json`. A crash or
power loss during the write leaves either the old file or the new one, never a half-written one.

Writing in place would leave truncated JSON, which reads back as corrupt on next launch and
silently resets every preference — the failure mode this is here to prevent.

## Versioning

`version` is the schema version, currently `1`. It exists so a future incompatible change has
somewhere to branch:

- A **compatible** change — a new field, a new enum variant, a whole new *section* — does not
  bump `version`. `#[serde(default)]` already handles it, section included: `window` was added
  this way, and a file written before it existed loads with the shipped behaviour in every one
  of its fields.
- An **incompatible** change — a field's meaning or type changing — bumps `version` and adds a
  migration step in `load` that reads the old shape and writes the new one.

A file with a `version` higher than the build understands is treated as unreadable: log and use
defaults. Do not guess at a schema from the future.

## Sections

The settings screen is honest about what is not built. Every category works today. Three of the
streaming pages it can show are placeholders, and the switches for them say so.

The screen is a root page of categories, each drilling into its own page. They stand in a grid or in
a list, by the buttons at the top (`ui.settings_view`). Each carries the values currently in force, so
the root reads as a status page as much as a menu.

| Category | Contents | State |
|---|---|---|
| General | language, region and clock, nickname, navigation hints, and the way to Credits | works |
| Look and Feel | skin, theme, accent, UI gradients, library background, artist and genre banners, density, motion, app transparency, album art, window | works |
| Visualizer | live preview, main and mini player switches, preset and cycling, blend, sensitivity, dimming, hiding the artwork, quality, frame rate | works |
| Lyrics | show by default, follow the playing line, text size, embedded/sidecar scanning, preferred source, LRCLIB auto-search, write fetched lyrics into files | works |
| Audio | output device, exclusive mode, buffer size, output status | works |
| Library | music folders, rescan, index status | works |
| Streaming | show/hide Discover, the file to play, download folder, cache size and Clear, show/hide the Radio, Podcasts and Servers pages | works; those last three pages are placeholders |
| DSP | ReplayGain (mode, preamp, clipping prevention), equaliser and preamp, tone, limiter, balance, stereo width, tempo, crossfade, indicator lamp colours | works |

The sub-page is held in `ui.settingsPage` rather than in the view, because selecting Settings in
the nav rail while already inside a page must return to the root list, and the rail talks to
`ui.go`.

Phase 2 extends this screen with the Audio section; it does not build a second one.

### Support

The last row of General: the author's picture, a link to their Ko-fi page and a Solana address with a
button that copies it. The address is in `src/lib/support/SupportRow.svelte`. The Ko-fi link is a name
to the backend like the ones on the Credits page, and its address is in `credits.rs`. Nothing is sent
anywhere until the link is opened, and none of it is a setting.

### Credits

Most of the licences Auvyrix's libraries are under ask for their notice to go wherever the program
does, so the page is how that is kept to: the installer puts no notices file beside the program. It
is opened from General, and back returns there. It holds no settings. It gives statements, the main
libraries and what each does, the online services, the MilkDrop presets, and every library that ships
with its licence.

The list, `src/lib/credits/libraries.json`, is generated: `npm run credits` asks Cargo which crates are
linked into the program and Vite which packages are left in the bundle, and copies each one's licence
text. A library without a text fails the run. Its text then goes in `tools/licenses/`, from the
library's own repository. `npm run credits -- --check` says whether the list is stale.

What the main libraries are *for*, and the online services, are tables in `src/lib/credits/index.ts`.

## The one-frame cost

Settings arrive one IPC round-trip after mount, so a non-default skin paints one frame late.

The usual fix — an inline `<script>` in `index.html` that sets the attributes before first paint
— is not available here. The CSP is `script-src 'self'` with no `unsafe-inline`, and widening it
to work around a cosmetic issue is exactly what the security audit forbids.

Instead the defaults are chosen to make the frame invisible: `aurora` and `dark` match the
window's `backgroundColor` of `#0A0C11`, so the first frame is the right colour even when the
chosen skin is not yet applied.

## Outside Tauri

`npm run dev` in a plain browser has no backend. `ipc.getSettings()` rejects with
`IpcUnavailableError`, the store keeps its defaults, and the screen still works — skins switch,
nothing persists. Callers swallow that one error and log anything else; see `docs/ipc.md`.
