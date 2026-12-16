# Auvyrix skins

The interface has four independent appearance axes. Separating them is what keeps the
stylesheet small: three skins times two themes is six looks from two short files each, not six
hand-written variants.

| Axis | Attribute | Values | Owns |
|---|---|---|---|
| Theme | `data-theme` | `dark`, `light` | colour: surfaces, brand, text, lines, status |
| Skin | `data-skin` | `aurora`, `deck`, `mono` | form and motion: radii, elevation, control geometry, easing, durations |
| Density | `data-density` | `comfortable`, `compact` | scale: row heights, control sizes, gaps |
| Motion | `data-motion` | `full`, `reduced` | duration override |

All four are set on `<html>` by `settings.apply()` in `src/lib/stores/settings.svelte.ts`.
`system` is a theme *preference*, not a value: it resolves to `dark` or `light` before it
reaches the DOM.

## A skin may not change colour

This is the rule that makes the axes independent. A skin that redefined `--accent` or
`--bg-surface` would have to be written twice, once per theme, and every future theme would
have to be written three times.

Where a skin needs a different control surface it composes one from theme tokens:

```css
[data-skin="deck"] {
  --skin-ctl-bg: color-mix(in oklab, var(--text) 8%, transparent);
}
```

Never a raw hex. The composed value tracks the theme automatically, so `deck` works in light
mode without a second rule.

## The token contract

A skin file may override these tokens and nothing else. Overriding anything outside this list
is a bug, not a feature — it will look right in dark mode and wrong in light.

| Group | Tokens |
|---|---|
| Radii | `--r-xs` `--r-sm` `--r-md` `--r-lg` `--r-xl` `--r-full` |
| Elevation | `--shadow-1` `--shadow-2` `--shadow-3` (composed — see below; `--shadow-color` and `--shadow-strength` belong to the theme) |
| Motion | `--t-fast` `--t-med` `--t-slow` `--ease-out` `--ease-in-out` `--ease-spring` |
| Layout | `--titlebar-h` `--nowplaying-h` `--rail-w` `--rail-w-min` |
| Controls | `--ctl-size` `--ctl-size-sm` `--ctl-size-primary` `--ctl-radius` `--press-scale` |
| Rows | `--row-h` |
| Density | the same tokens again, under `[data-skin="x"][data-density="compact"]` |
| Artwork | `--art-size-bar` `--art-radius` `--art-tile-min` |
| Slider | `--slider-h` `--slider-thumb` |
| Composed | `--skin-ctl-bg` `--skin-ctl-bg-active` |

Adding a token to the contract is a deliberate change: declare it in `:root` in `tokens.css`
with a sensible default, add the row above, and only then override it in a skin.

## Elevation is composed, not literal

Shadows are the one place the two axes meet: a skin decides how much depth a control has, but
only the theme knows what colour a shadow should be. Dark surfaces take near-black at full
strength; light surfaces need a cooler, much weaker shadow, or every card looks smudged.

So the theme supplies `--shadow-color` and `--shadow-strength`, and a skin composes geometry
around them:

```css
[data-skin="deck"] {
  --shadow-2: 0 8px 26px rgb(var(--shadow-color) / calc(0.58 * var(--shadow-strength)));
}
```

A skin that writes a literal `rgb(0 0 0 / 0.6)` will look right in dark mode and wrong in light,
with nothing to catch it. Keep the composed form.

## Density lives inside each skin

Compact is declared per skin — `[data-skin="deck"][data-density="compact"]`, specificity (0,2,0)
beating the skin block.

It is not a shared multiplier for two reasons. A custom property cannot reference itself, so
`--ctl-size: calc(var(--ctl-size) - 4px)` is a cycle and resolves to nothing. And a uniform scale
factor would leave `mono` cramped below usable hit targets while barely touching `deck`. Real
numbers per skin are more lines and a better result.

## The three skins

### `aurora` — default

The look the app shipped with, now named. Soft radii, flat surfaces, a thin accent marker,
`--ease-out` at 120–220 ms. Controls are circular and modest; the press response is a small
scale. It is the quiet option and the one new work is designed against.

### `deck`

Art-forward and tactile, in the idiom of a dense mobile player: artwork is the largest thing on
screen, transport buttons are big enough to hit without looking, and every press has a visible
response.

- `--art-size-bar` grows and `--nowplaying-h` with it, so album art dominates the bar.
- `--ctl-size-primary` is noticeably larger and fully round; `--press-scale` drops further so a
  tap reads as a physical press.
- `--ease-spring` is used for the press and for direct-manipulation controls, and `--shadow-2`
  is heavier so controls sit above their surface rather than in it.

This is an original design. It reimplements *behaviour* common to the category — large artwork,
chunky transport, spring feedback — and shares no layout, drawing, or string with any
proprietary player. See `CONTRIBUTING.md`.

### `mono`

Dense and quiet, for large libraries on small windows. Square corners, elevation reduced to
hairlines, `--row-h` tightened, durations near-instant. Nothing moves that does not have to.

## Animate transform and opacity only

Unchanged by the skin system and not negotiable: animating `width`, `height`, `top`, `left`,
`filter`, `box-shadow` or `background` drops frames in WebView2. A skin changes *which* easing
and *how long*, never *what* is animated.

Skins express press feedback through `--press-scale` (a `scale`, which is a transform) rather
than through a size change, for exactly this reason.

## Reduced motion, and the specificity trap

`prefers-reduced-motion` collapses `--t-fast`, `--t-med` and `--t-slow` to `1ms`, which is what
makes token-based transitions automatically accessible.

The trap: a skin selector `[data-skin="deck"]` and `:root` have the *same* specificity, (0,1,0).
If a skin sheet is imported after the reduced-motion block, the skin's `--t-med` wins on source
order and the spring survives reduced motion — accessibility broken silently, with no error.

So the collapse lives in `reduced-motion.css`, imported **last** in `global.css`, and targets
`:root, [data-skin], [data-motion]`. Equal specificity, later source order, it wins. The same
file handles `[data-motion="reduced"]`, which is the user forcing reduced motion from Settings
regardless of the OS setting.

If you add a stylesheet after `reduced-motion.css` that sets a `--t-*` token, you have
reintroduced the bug.

## Adding a skin

1. Write `src/lib/styles/skins/<name>.css` with a `[data-skin="<name>"]` block overriding
   only contract tokens, plus a `[data-skin="<name>"][data-density="compact"]` block with the
   compact sizes.
2. Import it in `global.css`, before `reduced-motion.css` — which must stay last.
3. Add the id to `SkinId` in `src/lib/stores/settings.svelte.ts`.
4. Add the id to the `SkinId` enum in `src-tauri/src/settings.rs` — an unknown skin from the
   settings file must not reach the DOM.
5. Add an entry to the picker list in `src/lib/views/SettingsView.svelte`.

No component changes. A skin that needs a component change is not a skin; it is a layout, and
it needs its own discussion.

## Preview cards

Skin selectors are plain attribute selectors, not `html[data-skin]`. That is deliberate: the
preview card in Settings carries `data-skin` on its own wrapper, so it renders in the real
tokens of the skin it is advertising rather than a hand-faked mock that drifts from the truth.

## Originality

A skin, theme, or icon contributed to Auvyrix must be original work or compatibly licensed.
Do not port a skin, drawable set, or layout file from a proprietary player.
