<script lang="ts">
  /** One category on the Settings root page, as a row or as a card.
   *
   *  The summary line carries the current values, so the root reads as a
   *  status page rather than a menu: the skin and theme in force, the device
   *  the engine opened, how much is indexed. Drilling in is then a way to
   *  change something you can already see, not a way to find out what it is.
   *
   *  A `<button>`, so Enter, Space and the focus ring come from the platform.
   *  `phase` marks a category whose backend does not exist yet — same contract
   *  as `SettingsSection`: shown and labelled, never hidden and never enabled. */

  import { t } from '../i18n/index.svelte';
  import Icon from '../icons/Icon.svelte';
  import { iconTint } from '../icons/colors';
  import type { IconName } from '../icons/paths';
  import { settings } from '../stores/settings.svelte';

  interface Props {
    title: string;
    icon: IconName;
    /** Current values, shown under the title. */
    summary: string;
    /** Roadmap phase that implements this category; omitted when it works today. */
    phase?: number;
    /** Stand in a grid instead of a list. */
    card?: boolean;
    onOpen: () => void;
  }

  let { title, icon, summary, phase, card = false, onOpen }: Props = $props();

  const planned = $derived(phase !== undefined);

  /** The icon's own colour, or null to leave it on the accent. Same contract as
   *  the nav rail: Svelte drops the property when this is null. */
  const tint = $derived(settings.iconColors ? iconTint(icon) : null);
</script>

<button type="button" class="nav-row" class:card class:planned onclick={onOpen}>
  <span class="mark" style:--tint={tint}><Icon name={icon} size={card ? 21 : 17} /></span>
  <span class="text">
    <span class="title">
      {title}
      {#if planned}
        <span class="chip">{t('settings.phase', { phase: phase ?? 0 })}</span>
      {/if}
    </span>
    <span class="summary" class:truncate={!card} title={summary}>{summary}</span>
  </span>
  {#if !card}
    <span class="chevron"><Icon name="chevronRight" size={17} /></span>
  {/if}
</button>

<style>
  .nav-row {
    display: flex;
    align-items: center;
    gap: 13px;
    width: 100%;
    padding: 15px 18px;
    text-align: left;
    border: 1px solid var(--border);
    border-radius: var(--r-md);
    background: var(--bg-surface);
    box-shadow: var(--shadow-1);
    transition:
      background var(--t-fast) var(--ease-out),
      border-color var(--t-fast) var(--ease-out),
      scale var(--t-fast) var(--ease-spring);
  }

  .nav-row:hover {
    background: var(--bg-elevated);
    border-color: var(--border-strong);
  }

  .nav-row:active {
    scale: var(--press-scale);
  }

  .nav-row.card {
    flex-direction: column;
    align-items: flex-start;
    gap: 14px;
    height: 100%;
    min-height: 142px;
    padding: 18px;
  }

  .card .mark {
    width: 42px;
    height: 42px;
    border-radius: var(--r-md);
  }

  .card .text {
    flex: none;
    width: 100%;
    gap: 4px;
  }

  /* Two lines and then an ellipsis: a card has the height a row has not, and
     the whole of it is in the tooltip. */
  .card .summary {
    display: -webkit-box;
    -webkit-box-orient: vertical;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    overflow: hidden;
    line-height: 1.4;
  }

  /* A tinted field behind the glyph, the same treatment the nav rail gives
     its icons, so the two screens read as one set. `--tint` is set per row
     only when the icon-colours setting is on; without it the icon stays on the
     accent, which is how the row ships. */
  .mark {
    flex: none;
    display: grid;
    place-items: center;
    width: 34px;
    height: 34px;
    border-radius: var(--r-sm);
    background: color-mix(in oklab, var(--tint, var(--accent)) 14%, transparent);
    color: var(--tint, var(--accent));
    transition: scale var(--t-fast) var(--ease-spring);
  }

  .nav-row:hover .mark {
    scale: 1.06;
  }

  .text {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .title {
    display: flex;
    align-items: center;
    gap: 9px;
    font-family: var(--font-display);
    font-size: 15px;
    font-weight: 600;
    letter-spacing: -0.015em;
  }

  .summary {
    font-size: 12.5px;
    color: var(--text-muted);
  }

  .chip {
    padding: 2px 9px;
    border: 1px solid var(--border);
    border-radius: var(--r-full);
    font-family: var(--font);
    font-size: 10.5px;
    font-weight: 600;
    letter-spacing: 0.04em;
    text-transform: uppercase;
    color: var(--text-faint);
  }

  .chevron {
    flex: none;
    display: grid;
    place-items: center;
    color: var(--text-faint);
  }

  /* A planned category still opens — the page inside says what is coming and
     renders its controls inert. Only the title is dimmed, so the row does not
     read as disabled when it is reachable. */
  .planned .title {
    color: var(--text-muted);
  }
</style>
