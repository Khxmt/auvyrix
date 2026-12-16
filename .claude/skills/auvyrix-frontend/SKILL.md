---
name: auvyrix-frontend
description: Build or change the Auvyrix webview UI — Svelte 5 components in src/, rune state in src/lib/stores/*.svelte.ts, design tokens, animation, and the typed IPC wrapper. Use when adding a screen or component (player, library views, settings, EQ curve, queue), wiring UI to a Rust command, touching src/lib/styles/tokens.css or global.css, working on icons in src/lib/icons/, virtualizing a long list, or fixing layout/animation jank in WebView2. Not for Rust, audio, or anything under src-tauri/ — use auvyrix-backend for those.
---

# Auvyrix frontend

Svelte 5 + TypeScript + Vite, rendered in WebView2 inside Tauri 2. **Presentation only.**

## The one rule that shapes everything

The frontend never computes playback truth. It renders what the engine reports.

Most important for the bit-perfect badge: the UI cannot infer it. Only the engine knows
whether the device accepted the native format and whether the DSP chain was genuinely
bypassed. `player.bitPerfect` is set from an engine event and nothing else — never derived
from "exclusive is on" or from a format comparison in TS.

No audio logic, no filesystem access, no network calls in `src/`. If the UI needs data,
it goes through a Rust command.

## Layout

```
src/
  main.ts                    mount(App) — the only entry
  App.svelte                 shell: TitleBar / NavRail+main / NowPlayingBar
  lib/
    ipc.ts                   typed wrapper over invoke — the ONLY place invoke appears
    tauri.ts                 inTauri guard
    stores/
      player.svelte.ts       PlayerState rune class + formatTime()
      ui.svelte.ts           UiState: view, playerOpen, railCollapsed, query
    styles/
      tokens.css             all colour/radius/motion/layout variables
      global.css             resets + base element styles
    icons/
      Icon.svelte            renderer
      paths.ts               original SVG path data
    TitleBar.svelte  NavRail.svelte  NowPlayingBar.svelte
    Slider.svelte            direct-manipulation slider (seek, volume)
    Placeholder.svelte
```

Imports use relative paths today; `$lib` aliases are configured in `tsconfig.json`
(`paths`) but **not in `vite.config.ts`** — if you start using `$lib/...`, add the matching
`resolve.alias` to the Vite config in the same change or the build breaks.

## State: rune classes, not stores

State lives in `.svelte.ts` classes exported as a singleton. Never `writable()` / `readable()`.

```ts
class ThingState {
  value = $state(0);
  readonly doubled = $derived(this.value * 2);
  readonly label = $derived.by(() => { /* multi-statement derivation */ });
  act() { this.value += 1; }
}
export const thing = new ThingState();
```

- `$state` for mutable fields, `$derived` for one-expression computations,
  `$derived.by` when you need statements.
- Components get props via `interface Props` + `let { ... }: Props = $props()` with
  defaults in the destructure (see `Slider.svelte`).
- `$effect` for side effects only (the `App.svelte` `app_info` fetch is the pattern).
- No `any`. `tsconfig.json` runs `strict`, `noUnusedLocals`, `noUncheckedIndexedAccess`
  and `verbatimModuleSyntax` — use `import type` for type-only imports.

Add a new screen by extending `ViewId` in `ui.svelte.ts`, adding the nav entry, and
switching on `ui.view` in `App.svelte`'s `<main>`.

## IPC

Every backend call goes through `src/lib/ipc.ts`. To add one:

1. Add the return interface (`snake_case` fields — they come straight from serde).
2. Add an entry to the `Commands` interface: `{ args: ..., returns: ... }`.
3. Add a camelCase method to the exported `ipc` object.

Outside Tauri (`npm run dev` in a plain browser) calls reject with `IpcUnavailableError`.
Callers must tolerate that — swallow that one error, log anything else:

```ts
.catch((e) => { if (!(e instanceof IpcUnavailableError)) console.error('cmd failed', e); });
```

Engine state arrives as **one coalesced event at ~60 Hz**, not per-frame IPC. When wiring
events, subscribe once at the shell level and write into the store; do not open a listener
per component.

## Styling

- **Never hard-code a colour.** Use the tokens in `src/lib/styles/tokens.css`.
  Need a new colour? Add a token there (both `:root` and `[data-theme="light"]`) and keep
  it in sync with `tools/gen_icons.py`, which shares the brand values.
- Component CSS is scoped inside `<style>` in the `.svelte` file. `global.css` is for
  resets and bare-element styles only.
- 2-space indent. Radii, shadows, type and layout heights are all tokens
  (`--r-md`, `--shadow-2`, `--titlebar-h`, `--nowplaying-h`, `--rail-w`).

## Animation

**Animate `transform` and `opacity` only.** Anything else drops frames in WebView2 —
no animating `width`, `height`, `top`, `left`, `filter`, `box-shadow`, or `background`.

Use the motion tokens: `--t-fast` 120ms, `--t-med` 220ms, `--t-slow` 380ms, with
`--ease-out` / `--ease-in-out`, and `--ease-spring` reserved for direct-manipulation
gestures. `prefers-reduced-motion` already collapses the durations to 1ms via tokens, so
token-based transitions are automatically accessible — hand-written durations are not.

## Interaction

Pointer-driven controls follow `Slider.svelte`: `setPointerCapture` on down, a local
`draft` value while dragging so engine updates don't fight the drag, `onInput` live and
`onCommit` on release. Keyboard support and an ARIA role are not optional.

## Performance

Long lists are virtualized — a 50k-track library must scroll at 60 fps. Render a window
plus overscan, keyed by stable track id, with fixed row height so the scrollbar is honest.
Artwork is requested through the asset protocol at thumbnail size, never full resolution.

## Before you push

```sh
npm run check     # svelte-check + tsc, must be clean
npm run build     # must succeed; CI runs both on windows-latest
```
