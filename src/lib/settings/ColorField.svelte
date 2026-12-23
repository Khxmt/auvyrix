<script lang="ts">
  /** Colour picker: a row of swatches plus a hex field.
   *
   *  A radio group rather than a row of buttons, for the same reason as
   *  `SegmentedControl` — a screen reader should announce one choice with n
   *  options, not n unrelated buttons — and with the same roving tabindex, so
   *  the group is one tab stop and the arrow keys move within it.
   *
   *  The first swatch is the shipped default, which is `null` rather than a
   *  colour: "no override" has to be reachable, and it is not the same thing as
   *  picking the colour that happens to be the current default. For the accent
   *  that default is the theme's own, written to both themes, so choosing dark
   *  teal and then switching to light keeps dark teal.
   *
   *  Used for the accent and for the DSP indicator lamps. The two differ only
   *  in what the first swatch stands for and what it is called, which is why
   *  `defaultColor` and `defaultName` are props rather than a second copy of
   *  this file.
   *
   *  The hex field commits only a complete, valid value. Typing `#2` must not
   *  repaint the interface, and a half-typed colour is not an error worth
   *  reporting — only a finished one that is wrong. */

  import { t, type MessageKey } from '../i18n/index.svelte';
  import { ACCENT_PATTERN } from '../stores/settings.svelte';

  interface Props {
    /** The stored override, or null for the theme's own accent. */
    value: string | null;
    presets: { hex: string; name: MessageKey }[];
    onChange: (accent: string | null) => void;
    /** Names the group for assistive technology. */
    label: string;
    /** What the first swatch is called. */
    defaultName?: string;
    /** What the first swatch shows, as a CSS colour. Defaults to the accent,
     *  which is what "theme default" means. */
    defaultColor?: string;
  }

  let {
    value,
    presets,
    onChange,
    label,
    defaultName = t('color.themeDefault'),
    defaultColor = 'var(--accent)'
  }: Props = $props();

  /** What the hex field shows. Separate from `value` so a partial entry can sit
   *  in the input without being a selection, the same way `Slider` keeps a
   *  draft while dragging. */
  let draft = $state('');

  /** The committed value this field was last filled from.
   *
   *  A plain field, not `$state`: it exists only to tell the effect below
   *  whether `value` changed, and writing it must not invalidate anything —
   *  the same reasoning as `ui.playerArtOrigin`. `undefined` is "never filled",
   *  which is distinct from the `null` that means "theme default", and is what
   *  makes the effect fill the field on mount. */
  let filledFrom: string | null | undefined = undefined;

  /** The committed value changing from elsewhere — a swatch, a reset — should
   *  show in the field. Typing must not fight it, so the sync is keyed on the
   *  committed value and not on every keystroke. */
  $effect(() => {
    if (value === filledFrom) return;
    filledFrom = value;
    draft = value ?? '';
  });

  const options = $derived<{ accent: string | null; name: string }[]>([
    { accent: null, name: defaultName },
    ...presets.map((p) => ({ accent: p.hex, name: t(p.name) }))
  ]);

  const index = $derived(options.findIndex((o) => o.accent === value));

  /** A finished entry that is not a colour. Blank is not an error — it is how
   *  the field says "nothing typed yet". */
  const malformed = $derived(draft.trim() !== '' && !ACCENT_PATTERN.test(draft.trim()));

  let group: HTMLDivElement | undefined = $state();

  function move(delta: number) {
    const next = options[(index + delta + options.length) % options.length];
    if (!next) return;
    onChange(next.accent);
    // The newly checked swatch is the only one in the tab order, so move focus.
    queueMicrotask(() => group?.querySelector<HTMLElement>('[aria-checked="true"]')?.focus());
  }

  function onKeyDown(e: KeyboardEvent) {
    if (e.key === 'ArrowRight' || e.key === 'ArrowDown') move(1);
    else if (e.key === 'ArrowLeft' || e.key === 'ArrowUp') move(-1);
    else return;
    e.preventDefault();
  }

  function commit() {
    const entry = draft.trim();
    if (entry === '') {
      onChange(null);
      return;
    }
    if (ACCENT_PATTERN.test(entry)) onChange(entry.toLowerCase());
  }
</script>

<div class="field">
  <div bind:this={group} class="swatches" role="radiogroup" aria-label={label}>
    {#each options as option (option.accent ?? 'default')}
      <button
        type="button"
        role="radio"
        class="swatch"
        class:on={option.accent === value}
        class:theme={option.accent === null}
        aria-checked={option.accent === value}
        tabindex={option.accent === value ? 0 : -1}
        title={option.name}
        aria-label={option.name}
        style:--swatch={option.accent ?? defaultColor}
        onclick={() => onChange(option.accent)}
        onkeydown={onKeyDown}
      ></button>
    {/each}
  </div>

  <input
    type="text"
    class="hex"
    class:bad={malformed}
    bind:value={draft}
    oninput={commit}
    onblur={() => (draft = value ?? '')}
    placeholder="#rrggbb"
    spellcheck="false"
    autocomplete="off"
    maxlength="7"
    aria-label={t('color.asHex', { label })}
    aria-invalid={malformed ? 'true' : undefined}
  />
</div>

<style>
  .field {
    display: flex;
    align-items: center;
    gap: 10px;
    flex-wrap: wrap;
    justify-content: flex-end;
  }

  .swatches {
    display: inline-flex;
    gap: 6px;
  }

  .swatch {
    width: calc(var(--ctl-size) - 10px);
    height: calc(var(--ctl-size) - 10px);
    border-radius: var(--r-full);
    background: var(--swatch);
    /* The ring is drawn with box-shadow rather than a border so the swatch keeps
       its full diameter whether selected or not — a border would shrink the
       colour by 2px on selection, which reads as a jump. box-shadow is static
       here; only `scale` transitions. */
    box-shadow: 0 0 0 1px var(--border-strong) inset;
    transition:
      box-shadow var(--t-fast) var(--ease-out),
      scale var(--t-fast) var(--ease-spring);
  }

  .swatch:hover {
    scale: 1.08;
  }

  .swatch:active {
    scale: var(--press-scale);
  }

  .swatch.on {
    box-shadow:
      0 0 0 2px var(--bg-surface),
      0 0 0 4px var(--accent);
  }

  /* The default reads as "not a colour choice": the colour shows through a ring
     rather than filling the circle. Composed from `--swatch`, so the accent's
     default is the accent and a lamp's is that lamp's own colour — for the
     accent this mixes to exactly `--accent-soft`. */
  .swatch.theme {
    background: color-mix(in oklab, var(--swatch) 18%, transparent);
    box-shadow: 0 0 0 1px var(--swatch) inset;
  }

  .swatch.theme.on {
    box-shadow:
      0 0 0 1px var(--swatch) inset,
      0 0 0 2px var(--bg-surface),
      0 0 0 4px var(--accent);
  }

  .hex {
    width: 9ch;
    padding: 0 9px;
    height: calc(var(--ctl-size) - 8px);
    border: 1px solid var(--border);
    border-radius: var(--r-sm);
    background: var(--bg-base);
    outline: none;
    font-family: var(--font-mono);
    font-size: 12px;
    color: var(--text);
    transition: border-color var(--t-fast) var(--ease-out);
  }

  .hex:focus {
    border-color: var(--accent);
  }

  .hex::placeholder {
    color: var(--text-faint);
  }

  .hex.bad {
    border-color: var(--danger);
    color: var(--danger);
  }
</style>
