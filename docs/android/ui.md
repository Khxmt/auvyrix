# Android interface

**Design only.** See the [status](README.md). It is the desktop interface on a smaller screen: the same
components, stores, tokens and skins. What changes is the frame around the screens and how a finger is read.

The layout and navigation below come from Auvyrix's own screens (`ViewId` in `src/lib/stores/ui.svelte.ts`)
and ordinary Android conventions. See [where the design comes from](README.md#where-the-design-comes-from).

## Brand

| Asset | Source | On Android |
|---|---|---|
| Launcher icon | `tools/gen_icons.py` | An adaptive icon: the five bars as the foreground, the ink tile as the background |
| Themed icon | the same bars, one colour | The monochrome layer, tinted by the launcher |
| Notification icon | the same bars, white on clear | Android draws only its shape |
| In-app mark | `src/lib/PulseMark.svelte` | Unchanged, with its setting and reduced motion |
| Interface icons | `src/lib/icons/paths.ts` | Unchanged |
| Splash screen | the foreground on `--bg-base` | Shown by the system while the webview starts |

The colours stay the shared ones: tile `#141821` to `#0A0C11`, bars `#22D3EE` to `#2DD4BF`.

`gen_icons.py` draws the bars and the tile as one picture, corners included. Android cuts its own shape out
of a [foreground and a background](https://developer.android.com/develop/ui/views/launch/icon_design_adaptive),
so the script needs a mode that writes them apart. A layer is 108 dp square and only the middle 66 dp is sure to be
seen, so the bars stay inside that. The one-colour layer is used from Android 13.
Using the finished tile as a foreground would show a rounded square inside a circle. No icon is redrawn by
hand: everything stays reproducible from the script.

## Layouts

Chosen by width, not by asking whether this is a phone. A folded phone, a tablet and a split screen then
work without cases of their own.

| Width | Frame |
|---|---|
| under 620 px | Bottom bar, one column. Phones |
| 620 to 979 px | The rail as icons (`railCompact`). Small tablets, phones on their side |
| 980 px and up | The full rail, as on desktop. Tablets |

620 is the step `ui.windowNarrow` already uses. At that width the desktop keeps a narrow rail and the phone
gets a bottom bar, so the condition is width *and* being the Android build: a small desktop window does
not change.

```
 phone, browsing             phone, player open
┌──────────────────────┐    ┌──────────────────────┐
│ status bar (inset)   │    │ status bar (inset)   │
│ Library        ⌕  ⋮  │    │ ⌄    mark    ♪  ☰  ⋮ │
│ Songs Albums Artists…│    │                      │
├──────────────────────┤    │      ┌────────┐      │
│ ▒ Title              │    │   ┌──┤ cover  ├──┐   │
│   Artist · Album     │    │   └──┤        ├──┘   │
│ ▒ Title              │    │      └────────┘      │
│   Artist · Album     │    │  Title               │
│ ▒ Title              │    │  Artist              │
│   Artist · Album     │    │  ──────●──────────── │
├──────────────────────┤    │  ⤨   ⏮   ⏯   ⏭   ↻  │
│ ▒ now playing     ⏯  │    │  FLAC 16/44.1        │
├──────────────────────┤    │  Equaliser    Sound  │
│ ♫    ◎    ≡    ⚙    │    │                      │
│ gesture bar (inset)  │    │ gesture bar (inset)  │
└──────────────────────┘    └──────────────────────┘
```

## Navigation

Thirteen entries fit a rail and not a thumb. They become four places.

| Bottom bar | Holds | `ViewId` |
|---|---|---|
| Library | Tabs: Songs, Albums, Artists, Genres, Folders | `songs` `albums` `artists` `genres` `folders` |
| Discover | The Discover home page, search, and Downloads in its header with the count of unfinished files | `discover` `downloads` |
| Playlists | Playlists, and Queue with Recently played in its header | `playlists` `queue` |
| Settings | The same root list and sub-pages | `settings` |

- **The views do not change, only what leads to them.** Each tab calls `ui.go` with the `ViewId` it always
  had. There is no router to add.
- **Radio, Podcasts and Servers** appear as sections of Discover when they are built, by the same settings.
- **With Discover hidden** in the settings, the bar has three places. Downloads then moves to Settings while
  its list is not empty, so that an unfinished file is never out of reach.
- **Each place remembers** its tab and how far it was scrolled. Pressing the one you are in goes to its top.
- `ui.go` closes any detail screen, which is right for the bottom bar and is what it does today.

`BottomBar.svelte` is a new component beside `NavRail.svelte`. The list of entries, now inside
`NavRail`, moves to a shared file so that the two cannot disagree. `TitleBar.svelte` is not mounted: Android
has no window to drag, minimise or close.

### Back

Back undoes the last thing that covered the screen. In this order, the first that applies:

1. an open menu or dialog
2. the player's queue pane or lyrics, when they cover it
3. the full-screen player (`ui.closePlayer`)
4. an album, artist, genre or Discover page: one step, by the trail it was reached through
5. a Settings sub-page (`ui.closeSettingsPage`)
6. any place other than Library: to Library
7. otherwise, leave the app. The music goes on

Tauri 2.13 [takes over Back only while a listener is registered](https://v2.tauri.app/blog/tauri-2.13/), and
otherwise lets Android show its own animation of going home. So the listener is registered while one of 1 to 6
applies and removed when none does. Registered all the time, it would switch that animation off.

One function decides the order, in the `ui` store. Every overlay asking for Back by itself is how two of them
close at once.

## Touch

The Windows app has this already, for touch screens: the tap, the long press, the ⋮, `data-input` and the sizes
per skin. See [the frontend conventions](../architecture.md#frontend-conventions). What is left for the phone is
marked by its own numbers below, which are larger.

| Desktop | Phone | Note |
|---|---|---|
| Click selects a row | Tap plays it | below |
| Double-click plays | – | |
| Right click opens the menu | Long press, or the ⋮ at the end of a row | The same `ContextMenu.svelte`, as a sheet from the bottom |
| Hover shows a control | The control is always shown | Hover rules go behind `@media (hover: hover)` |
| Wheel on a fader or knob | Drag | They use pointer events already |
| Double-click resets a knob | Double-tap | To be tried; long press if it fights the drag |
| Ctrl+Q | – | |
| Drag a cover sideways | The same | `PlayerView` has it already |
| Click the bar to open the player | Tap, or drag it up | |
| Close button | Drag the player down, or Back | |

**A tap plays, though on the desktop a click does not.** [The desktop's reason](../architecture.md#frontend-conventions)
is the stray click on the way to the scrollbar. A finger scrolls by dragging, which is not a tap, and has no
double-click to fall back on. A tap on the row already playing pauses it, through the same `playOrToggle` that
the menu uses.

A long press must not also count as a tap when the finger lifts, and must be cancelled by movement, or every
slow scroll opens a menu.

**Gestures at the edges belong to Android.** A swipe from the left or right edge is Back. The cover pager and
the equaliser keep clear of them, and no gesture is the only way to do anything: each has a button.

## Sizes

Android asks for [touch targets of at least 48 dp](https://developer.android.com/develop/ui/compose/accessibility/api-defaults).
In a webview with a device-width viewport, one CSS pixel is one dp. The desktop's rows and controls are smaller:

| Token | `aurora` | `deck` | `mono` | Phone, at least |
|---|---|---|---|---|
| `--row-h` | 36 | 46 | 28 | 56, for two lines and a cover |
| `--ctl-size` | 34 | 42 | 28 | 48 |
| `--ctl-size-primary` | 38 | 54 | 30 | 64 |
| `--slider-thumb` | 12 | 16 | 10 | 20, with 48 to grab |

Touch is a value on the page, `data-input="touch"`, beside the
[existing axes](../ui-skins.md#touch-is-another-set-of-numbers). Each skin gives its own numbers under it, for the reason each gives its own for
compact density: one multiplier leaves `mono` too small and `deck` too large. A skin stays recognisable by
its shapes and motion. These are the tokens in the skin contract already, so no component changes for it.

`--art-tile-min` is 168 in `aurora`, which gives two columns at 360 px less its margins only if it comes down to
about 150.

## Insets and the keyboard

An app that targets Android 15 or later
[draws behind the system bars](https://developer.android.com/develop/ui/views/layout/edge-to-edge). The page
must leave room for them itself.

- `index.html` gets `viewport-fit=cover`, and the frame pads by `env(safe-area-inset-*)`. Those have to be checked
  on real phones: how a webview fills them has varied by version. If they are wrong, the host sends the numbers.
- The cover backdrop runs behind the bars. Controls do not.
- Light and dark icons in the status bar follow the theme, set by the host.
- The keyboard must not cover the search field or push the bottom bar up over the list.

## The player

`PlayerView.svelte` has steps for narrow windows already, at 980, 820, 760 and 620 px. The phone layout is
one more, and mostly a matter of what goes:

- The cover may take more of the width. `edge` is 40% of the pager, bounded for a wide window; on a phone the
  neighbours need only show at the sides.
- The volume knob and mute are not shown, for the reason in [settings](architecture.md#settings).
- The queue pane and the lyrics cover the artwork, and do not sit beside it.
- The Equaliser and Sound panels fill the screen. Ten faders at 360 px are about 34 px each, which is too narrow
  to touch one without its neighbour, so on a phone the curve is the control and the faders scroll sideways.
- Sideways, the cover goes left and the controls right.

## Performance

The [desktop rules](../architecture.md#frontend-conventions) hold: only `transform` and `opacity` move, and
long lists are virtualized. A phone adds three.

- **Blur is expensive.** The blurred cover backdrop must be measured on a cheap phone. If it costs frames, a
  small image blurred once replaces the live filter.
- **Stop when hidden.** With no visible page there is nothing to draw, and no events are sent to it.
- **WebView varies.** The build targets `chrome120` (`vite.config.ts`). Android System WebView is updated
  through the store and may be older on a neglected phone. The app says so on a page that needs nothing new,
  and does not show a blank screen.

## Accessibility

What the desktop does already: roles, labels and reduced motion. Added here:

- TalkBack can reach and work everything, including the seek bar and the faders
- The system's font size is followed up to 200% without text being cut off
- Android's "remove animations" arrives as `prefers-reduced-motion`; to be confirmed on a phone
