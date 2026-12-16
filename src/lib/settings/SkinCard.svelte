<script lang="ts">
  /** A selectable skin, previewed in its own skin.
   *
   *  The card carries `data-skin` (and `data-density`) on its own wrapper, so
   *  the skin stylesheets style it directly. That is why skin selectors are
   *  written as plain attribute selectors rather than `html[data-skin]` — the
   *  preview shows the real tokens instead of a hand-faked mock that drifts
   *  from the thing it is advertising. */

  import Icon from '../icons/Icon.svelte';
  import type { SkinId, DensityId } from '../stores/settings.svelte';

  interface Props {
    id: SkinId;
    name: string;
    blurb: string;
    selected: boolean;
    /** Mirrored onto the preview so it reflects the live density too. */
    density: DensityId;
    onSelect: (id: SkinId) => void;
    /** Arrow-key navigation within the group; +1 next, -1 previous. */
    onNavigate: (delta: number) => void;
  }

  let { id, name, blurb, selected, density, onSelect, onNavigate }: Props = $props();

  /** Keyboard handling belongs on the radio, not the group: the group is never
   *  a tab stop under a roving tabindex, so a handler there would never fire. */
  function onKeyDown(e: KeyboardEvent) {
    if (e.key === 'ArrowRight' || e.key === 'ArrowDown') onNavigate(1);
    else if (e.key === 'ArrowLeft' || e.key === 'ArrowUp') onNavigate(-1);
    else return;
    e.preventDefault();
  }
</script>

<button
  type="button"
  role="radio"
  class="card"
  class:selected
  aria-checked={selected}
  tabindex={selected ? 0 : -1}
  onclick={() => onSelect(id)}
  onkeydown={onKeyDown}
>
  <!-- Scoped to the card: everything inside renders in this skin's tokens. -->
  <div class="preview" data-skin={id} data-density={density} aria-hidden="true">
    <div class="art"><Icon name="album" size={18} /></div>
    <div class="stack">
      <div class="bars">
        <span class="bar wide"></span>
        <span class="bar narrow"></span>
      </div>
      <div class="track"><span class="fill"></span></div>
      <div class="transport">
        <span class="ctl sm"><Icon name="prev" size={11} /></span>
        <span class="ctl primary"><Icon name="play" size={13} /></span>
        <span class="ctl sm"><Icon name="next" size={11} /></span>
      </div>
    </div>
  </div>

  <div class="meta">
    <span class="name">
      {name}
      {#if selected}
        <Icon name="check" size={14} />
      {/if}
    </span>
    <span class="blurb">{blurb}</span>
  </div>
</button>

<style>
  .card {
    display: flex;
    flex-direction: column;
    gap: 10px;
    flex: 1 1 0;
    min-width: 0;
    padding: 12px;
    text-align: left;
    border: 1px solid var(--border);
    border-radius: var(--r-md);
    background: var(--bg-base);
    transition:
      border-color var(--t-fast) var(--ease-out),
      scale var(--t-fast) var(--ease-spring);
  }

  .card:hover {
    border-color: var(--border-strong);
  }

  .card:active {
    scale: 0.985;
  }

  .card.selected {
    border-color: var(--accent);
    background: var(--bg-selected);
  }

  /* --- preview: styled by the skin sheets via data-skin on .preview --- */

  .preview {
    display: flex;
    align-items: center;
    gap: 9px;
    height: 72px;
    padding: 10px;
    border-radius: var(--r-sm);
    background: var(--bg-surface);
    pointer-events: none;
  }

  .art {
    display: grid;
    place-items: center;
    flex: none;
    /* Scaled down from the real bar artwork so the proportion still reads. */
    width: calc(var(--art-size-bar) * 0.72);
    height: calc(var(--art-size-bar) * 0.72);
    border-radius: var(--art-radius);
    background: var(--bg-elevated);
    color: var(--text-faint);
    box-shadow: var(--shadow-1);
  }

  .stack {
    display: flex;
    flex-direction: column;
    gap: 6px;
    flex: 1;
    min-width: 0;
  }

  .bars {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .bar {
    height: 5px;
    border-radius: var(--r-xs);
    background: var(--border-strong);
  }

  .bar.wide {
    width: 70%;
  }

  .bar.narrow {
    width: 42%;
    opacity: 0.6;
  }

  .track {
    position: relative;
    height: var(--slider-h);
    border-radius: var(--r-full);
    background: var(--border-strong);
  }

  .fill {
    position: absolute;
    inset-block: 0;
    left: 0;
    width: 58%;
    border-radius: inherit;
    background: var(--accent-gradient);
  }

  .transport {
    display: flex;
    align-items: center;
    gap: 5px;
  }

  .ctl {
    display: grid;
    place-items: center;
    /* Scaled from the real control tokens, so a chunkier skin reads as chunkier. */
    width: calc(var(--ctl-size) * 0.58);
    height: calc(var(--ctl-size) * 0.58);
    border-radius: var(--ctl-radius);
    background: var(--skin-ctl-bg);
    color: var(--text-muted);
  }

  .ctl.sm {
    width: calc(var(--ctl-size-sm) * 0.58);
    height: calc(var(--ctl-size-sm) * 0.58);
  }

  .ctl.primary {
    width: calc(var(--ctl-size-primary) * 0.58);
    height: calc(var(--ctl-size-primary) * 0.58);
    background: var(--text);
    color: var(--bg-base);
    box-shadow: var(--shadow-2);
  }

  /* --- meta --- */

  .meta {
    display: flex;
    flex-direction: column;
    gap: 1px;
    min-width: 0;
  }

  .name {
    display: flex;
    align-items: center;
    gap: 6px;
    font-size: 13px;
    font-weight: 600;
  }

  .selected .name {
    color: var(--accent);
  }

  .blurb {
    font-size: 11.5px;
    line-height: 1.35;
    color: var(--text-muted);
  }
</style>
