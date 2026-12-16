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
  "ui": {
    "skin": "aurora",
    "theme": "dark",
    "density": "comfortable",
    "motion": "full",
    "gradient": "soft",
    "transparency": "off",
    "art_backdrop": "blend",
    "accent": null
  },
  "audio": {
    "device_id": null,
    "exclusive": false,
    "buffer_ms": 20
  },
  "library": {
    "last_folder": "C:\Users\you\Music",
    "folders": ["C:\Users\you\Music"]
  }
}
```

| Field | Values | Default |
|---|---|---|
| `ui.skin` | `aurora`, `deck`, `mono` | `aurora` |
| `ui.theme` | `dark`, `light`, `system` | `dark` |
| `ui.density` | `comfortable`, `compact` | `comfortable` |
| `ui.motion` | `full`, `reduced` | `full` |
| `ui.gradient` | `off`, `soft`, `vivid` | `soft` |
| `ui.transparency` | `off`, `subtle`, `strong` | `off` |
| `ui.art_backdrop` | `blend`, `default` | `blend` |
| `ui.accent` | `#rrggbb`, or `null` for the theme's accent | `null` |
| `audio.device_id` | WASAPI endpoint ID, or `null` for the system default | `null` |
| `audio.exclusive` | `true`, `false` | `false` |
| `audio.buffer_ms` | 5–1000, clamped on load | `20` |
| `library.last_folder` | any path, or `null` | `null` |
| `library.folders` | up to 64 paths, deduplicated | `[]` |

`last_folder` is the directory the Folders view reopens on launch. `folders` are the roots the
library scanner indexes and watches. Neither is validated on load: a folder can be renamed,
deleted or unplugged between runs, and the view treats a failed open as an empty list rather
than an error, while a missing root simply contributes no files to the next scan.

`folders` carries more weight than the rest of the file: it is also the webview's filesystem
allowlist. `assetProtocol.scope` is empty in `tauri.conf.json`, and `lib.rs` widens it at
startup to the artwork cache plus exactly these paths. Adding a folder in the settings screen
is therefore a grant of read access under it, which is why the list is explicit rather than
inferred from whatever has been played.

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

`audio.buffer_ms` is the exclusive-mode device period. Shared mode ignores it — there the
Windows mixer owns the period. An out-of-range value is clamped rather than rejected, the
same field-level recovery the appearance enums get.

Each is a typed enum in `src-tauri/src/settings.rs`, not a string. A value the Rust side does
not recognise never reaches the DOM as an unknown `data-skin`, where it would silently fall
back to unstyled defaults with nothing in the log to explain it.

## A bad settings file must not brick the app

Every failure path in `settings::load` — file missing, unreadable, truncated, invalid JSON,
unknown enum value — logs at `warn` and returns `Settings::default()`. Startup continues.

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

- A **compatible** change — a new field, a new enum variant — does not bump `version`.
  `#[serde(default)]` already handles it.
- An **incompatible** change — a field's meaning or type changing — bumps `version` and adds a
  migration step in `load` that reads the old shape and writes the new one.

A file with a `version` higher than the build understands is treated as unreadable: log and use
defaults. Do not guess at a schema from the future.

## Sections

The settings screen is honest about what is not built. Only Appearance does anything today;
everything else renders disabled with its phase number.

The screen is a root list of categories, each drilling into its own page. Every root row carries
the values currently in force, so the list reads as a status page as much as a menu.

| Category | Contents | State |
|---|---|---|
| Look and Feel | skin, theme, accent, UI gradients, density, motion, app transparency, album art | works |
| Audio | output device, exclusive mode, buffer size, output status | works |
| Library | music folders, rescan, index status | works |
| Playback | equalizer, ReplayGain, crossfade | phase 5 |

The sub-page is held in `ui.settingsPage` rather than in the view, because selecting Settings in
the nav rail while already inside a page must return to the root list, and the rail talks to
`ui.go`.

Phase 2 extends this screen with the Audio section; it does not build a second one.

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
