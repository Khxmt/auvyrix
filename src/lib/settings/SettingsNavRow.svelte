<script lang="ts">
  /** One category on the Settings root list.
   *
   *  The summary line carries the current values, so the root reads as a
   *  status page rather than a menu: the skin and theme in force, the device
   *  the engine opened, how much is indexed. Drilling in is then a way to
   *  change something you can already see, not a way to find out what it is.
   *
   *  A `<button>`, so Enter, Space and the focus ring come from the platform.
   *  `phase` marks a category whose backend does not exist yet — same contract
   *  as `SettingsSection`: shown and labelled, never hidden and never enabled. */

  import Icon from '../icons/Icon.svelte';
  import type { IconName } from '../icons/paths';

  interface Props {
    title: string;
    icon: IconName;
    /** Current values, shown under the title. */
    summary: string;
    /** Roadmap phase that implements this category; omitted when it works today. */
    phase?: number;
    onOpen: () => void;
  }

  let { title, icon, summary, phase, onOpen }: Props = $props();

  const planned = $derived(phase !== undefined);
</script>

<button type="button" class="nav-row" class:planned onclick={onOpen}>
  <span class="mark"><Icon name={icon} size={17} /></span>
  <span class="text">
    <span class="title">
      {title}
      {#if planned}
        <span class="chip">Phase {phase}</span>
      {/if}
    </span>
    <span class="summary truncate">{summary}</span>
  </span>
  <span class="chevron"><Icon name="chevronRight" size={17} /></span>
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

  .mark {
    flex: none;
    display: grid;
    place-items: center;
    color: var(--accent);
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
