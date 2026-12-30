# Auvyrix skins

The interface has six independent appearance axes. Separating them is what keeps the
stylesheet small: three skins times two themes is six looks from two short files each, not six
hand-written variants.

| Axis | Attribute | Values | Owns |
|---|---|---|---|
| Theme | `data-theme` | `dark`, `light` | colour: surfaces, brand, text, lines, status |
| Skin | `data-skin` | `aurora`, `deck`, `mono` | form and motion: radii, elevation, control geometry, easing, durations |
| Density | `data-density` | `comfortable`, `compact` | scale: row heights, control sizes, gaps |
| Motion | `data-motion` | `full`, `reduced` | duration override |
| Gradient | `data-gradient` | `off`, `soft`, `vivid` | `--accent-gradient`, `--surface-gradient` |
| Transparency | `data-transparency` | `off`, `subtle`, `strong` | `--bg-window` |

All six are set on `<html>` by `settings.apply()` in `src/lib/stores/settings.svelte.ts`.
`system` is a theme *preference*, not a value: it resolves to `dark` or `light` before it
reaches the DOM.

`data-input` (`mouse`, `touch`) sits beside them and is not an axis: nobody chooses it. It says
what the window is being used with, and `src/lib/stores/input.svelte.ts` writes it.

A seventh choice, the **accent**, is not an axis: it is a continuous value, so no attribute can
carry it and no stylesheet can match it. `apply()` writes it as an inline custom property on
`<html>` — `--accent`, a lightened `--accent-alt`, and an `--on-accent` computed for contrast —
and the rest of the family is mixed from `--accent` in `tokens.css`, so one override propagates.
Inline on `<html>` also outranks `[data-theme="light"]`, which is the intent: a colour someone
picked should not change when they flip the theme.

This is the codebase's only runtime token write, and `src/lib/tokens.ts` argues against reaching
for one. That argument holds for tokens the app defines. It does not cover a value only the user
can supply.

### Transparency is two halves

`data-transparency` clears `--bg-window`, which the title bar, the nav rail and the shell paint.
It does not create the backdrop behind it: that is Mica or Acrylic, applied from Rust in
`src-tauri/src/os/effects.rs`, because no stylesheet can ask Windows for it. Content surfaces stay
opaque — the Windows 11 pattern, and here also what keeps the feature correct. The reasoning is in
`transparency.css`; the short version is that `body`, `.shell` and `main` all paint a background
and three translucent layers compound to almost nothing.

## A skin may not change colour

This is the rule that makes the axes independent. A skin that redefined `--accent` or
`--bg-surface` would have to be written twice, once per theme, and every future theme would
have to be written three times.

The accent setting is not a counter-example. A *skin* may not change colour; the *user* may. The
override lands as an inline property on `<html>`, outside the skin sheets entirely, and every
skin keeps composing its surfaces from whatever `--accent` then is — which is exactly why
`color-mix` from a token, and never a literal, is the rule below.

Where a skin needs a different control surface it composes one from theme tokens:

```css
[data-skin="deck"] {
  --skin-ctl-bg: color-mix(in oklab, var(--text) 7%, transparent);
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
| Control depth | `--ctl-depth` `--ctl-face` `--ctl-rim` `--ctl-lift` |
| Rows | `--row-h` |
| Density | the same tokens again, under `[data-skin="x"][data-density="compact"]` |
| Touch | the same tokens again, under `[data-skin="x"][data-input="touch"]`, **after** compact |
| Artwork | `--art-size-bar` `--art-radius` `--art-tile-min` |
| Slider | `--slider-h` `--slider-thumb` |
| Composed | `--skin-ctl-bg` `--skin-ctl-bg-active` |

The control-depth group is how a transport key is raised and how far it sinks when pressed:
`--ctl-depth` is both the travel and the height of the key's edge, `--ctl-face` is its surface,
`--ctl-rim` the inset highlight and shade, and `--ctl-lift` the drop shadow under the edge. They
are composed from `--text` and from `--shadow-color`/`--shadow-strength` rather than from literals,
so one set of numbers is right in both themes — bar the rim's top highlight, which is white in both
because a raised key is lit from above however light the surface under it is. `mono` sets the four
to `none`/`0`, which is what makes
its transport flat; `deck` only deepens the travel. The play/pause key's own dark face
(`--ctl-primary-bg`, `--ctl-primary-bg-hover`, `--ctl-primary-face`, `--ctl-primary-rim`, `--ctl-primary-fg`) is a *colour*
and therefore belongs to the theme — it is deliberately dark in both, and a skin may not touch it.

Two tokens sit outside the contract because they belong to other axes, and a skin overriding
either would fight them: `--surface-gradient` (gradient axis, `gradient.css`) and `--bg-window`
(transparency axis, `transparency.css`). `--bg-window` is the window backing, deliberately
separate from `--bg-base`, which is also an *inset* surface — segmented controls, folder rows,
the player — and a transparent segmented control would be a hole in a settings row.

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

## Touch is another set of numbers

Under a finger each skin declares its rows and controls again, for the reason compact is declared
per skin. The block ties with compact on specificity and has to win, so it comes last in the file:
no density is small enough to matter when the target is a fingertip. No row or main control goes
below 40px.

| Token | `aurora` | `deck` | `mono` |
|---|---|---|---|
| `--row-h` | 48 | 54 | 44 |
| `--ctl-size` | 44 | 46 | 40 |
| `--ctl-size-sm` | 40 | 42 | 40 |
| `--ctl-size-primary` | 48 | 56 | 44 |
| `--slider-thumb` | 18 | 20 | 16 |

A control with a size of its own takes `max(26px, var(--hit-min))`. `--hit-min` is 0 with a mouse
and 40px under a finger, and is not a skin's to change. The mini player's strips are the exception:
they are too small for 40px keys, and stop at 29 to 40.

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

`gradient.css` and `transparency.css` are imported after the skins and before
`reduced-motion.css`. Neither declares a `--t-*` token, so neither can reintroduce the bug — but
keep them on that side of the line anyway, so the rule stays "nothing after reduced-motion"
rather than "nothing after it unless you checked".

If you add a stylesheet after `reduced-motion.css` that sets a `--t-*` token, you have
reintroduced the bug.

## Adding a skin

1. Write `src/lib/styles/skins/<name>.css` with a `[data-skin="<name>"]` block overriding
   only contract tokens, plus a `[data-skin="<name>"][data-density="compact"]` block with the
   compact sizes and a `[data-skin="<name>"][data-input="touch"]` block (after compact) with
   the touch sizes.
2. Import it in `global.css`, before `reduced-motion.css` — which must stay last.
3. Add the id to `SkinId` in `src/lib/ipc.ts` (the store re-exports it).
4. Add the id to the `SkinId` enum in `src-tauri/src/settings.rs` — an unknown skin from the
   settings file must not reach the DOM.
5. Add an entry to the picker list in `src/lib/views/settings/LookAndFeelPage.svelte`, and to
   `SKIN_NAMES` in `src/lib/views/SettingsView.svelte` so the root summary names it.

No component changes. A skin that needs a component change is not a skin; it is a layout, and
it needs its own discussion.

## Preview cards

Skin selectors are plain attribute selectors, not `html[data-skin]`. That is deliberate: the
preview card in Settings carries `data-skin` on its own wrapper, so it renders in the real
tokens of the skin it is advertising rather than a hand-faked mock that drifts from the truth.

## Originality

A skin, theme, or icon contributed to Auvyrix must be original work or compatibly licensed.
Do not port a skin, drawable set, or layout file from a proprietary player.
