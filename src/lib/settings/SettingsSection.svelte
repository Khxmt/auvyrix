<script lang="ts">
  /** A titled group of settings.
   *
   *  `phase` marks a section whose backend does not exist yet: it renders with
   *  its controls greyed out and labelled, rather than being hidden. Hiding it
   *  would leave no sign that the setting is coming; showing it enabled would
   *  be a lie. */

  import { t } from '../i18n/index.svelte';
  import type { Snippet } from 'svelte';
  import Icon from '../icons/Icon.svelte';
  import type { IconName } from '../icons/paths';

  interface Props {
    title: string;
    icon: IconName;
    blurb?: string;
    /** Roadmap phase that implements this section; omitted when it works today. */
    phase?: number;
    children: Snippet;
  }

  let { title, icon, blurb, phase, children }: Props = $props();

  const planned = $derived(phase !== undefined);
</script>

<section class="section" class:planned>
  <header>
    <span class="mark"><Icon name={icon} size={17} /></span>
    <h2>{title}</h2>
    {#if planned}
      <span class="chip">{t('settings.phase', { phase: phase ?? 0 })}</span>
    {/if}
  </header>

  {#if blurb}
    <p class="blurb">{blurb}</p>
  {/if}

  <div class="rows" aria-disabled={planned ? 'true' : undefined} inert={planned}>
    {@render children()}
  </div>
</section>

<style>
  .section {
    display: flex;
    flex-direction: column;
    gap: 2px;
    padding: 18px 20px;
    border: 1px solid var(--border);
    border-radius: var(--r-md);
    background: var(--bg-surface);
    box-shadow: var(--shadow-1);
  }

  header {
    display: flex;
    align-items: center;
    gap: 10px;
  }

  .mark {
    display: grid;
    place-items: center;
    color: var(--accent);
  }

  h2 {
    font-size: 15px;
    font-weight: 600;
  }

  .chip {
    padding: 2px 9px;
    border: 1px solid var(--border);
    border-radius: var(--r-full);
    font-size: 10.5px;
    font-weight: 600;
    letter-spacing: 0.04em;
    text-transform: uppercase;
    color: var(--text-faint);
  }

  .blurb {
    margin: 2px 0 0 27px;
    max-width: 62ch;
    font-size: 12.5px;
    color: var(--text-muted);
  }

  .rows {
    display: flex;
    flex-direction: column;
    margin-top: 12px;
  }

  /* Separators live here rather than in SettingRow: a row does not know whether
     it has a predecessor, and Svelte prunes a sibling selector a component
     cannot match within its own template. */
  .rows > :global(* + *) {
    border-top: 1px solid var(--border);
  }

  /* `inert` already removes interaction; the fade is the visible half. */
  .planned .rows {
    opacity: 0.4;
  }
</style>
