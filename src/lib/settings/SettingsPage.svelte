<script lang="ts">
  /** The frame around one Settings sub-page: a way back, a title, and the rows.
   *
   *  One place owns the back affordance so every page agrees on where it is and
   *  what Escape does. Escape is handled here rather than per page because the
   *  back button is the only thing every page shares.
   *
   *  Pages hold `SettingRow`s directly rather than a `SettingsSection` card:
   *  the page *is* the section once it has a page to itself, and nesting a
   *  titled card inside a titled page states the same heading twice. */

  import { t } from '../i18n/index.svelte';
  import type { Snippet } from 'svelte';
  import Icon from '../icons/Icon.svelte';
  import { ui, type SettingsPageId } from '../stores/ui.svelte';

  interface Props {
    title: string;
    blurb?: string;
    /** Roadmap phase that implements this page; omitted when it works today. */
    phase?: number;
    /** Lay the children out directly, without the card the rows sit in.
     *
     *  For a page whose content carries its own surfaces — the DSP panel is
     *  blocks of controls, not a list of labelled rows, and nesting those
     *  inside the rows card draws a border around a border. */
    bare?: boolean;
    /** The page this one is opened from, where back and Escape lead. Omitted
     *  for a category, which goes back to the root list. */
    parent?: { page: SettingsPageId; title: string };
    children: Snippet;
  }

  let { title, blurb, phase, bare = false, parent, children }: Props = $props();

  const planned = $derived(phase !== undefined);

  function back() {
    if (parent) ui.openSettingsPage(parent.page);
    else ui.closeSettingsPage();
  }

  function onKeyDown(e: KeyboardEvent) {
    if (e.key !== 'Escape') return;
    // The player is modal and owns Escape while it is open. A window listener
    // fires regardless of the `inert` on the content behind it, so without this
    // one Escape would close the player *and* drop out of the sub-page.
    if (ui.playerOpen) return;
    back();
    e.preventDefault();
  }
</script>

<svelte:window onkeydown={onKeyDown} />

<div class="page">
  <header class="head">
    <button type="button" class="back" onclick={back}>
      <Icon name="chevronLeft" size={17} />
      <span>{parent?.title ?? t('nav.settings')}</span>
    </button>
    <h1>
      {title}
      {#if planned}
        <span class="chip">{t('settings.phase', { phase: phase ?? 0 })}</span>
      {/if}
    </h1>
    {#if blurb}
      <p class="blurb">{blurb}</p>
    {/if}
  </header>

  <div
    class="rows"
    class:planned
    class:bare
    aria-disabled={planned ? 'true' : undefined}
    inert={planned}
  >
    {@render children()}
  </div>
</div>

<style>
  .page {
    display: flex;
    flex-direction: column;
    gap: 14px;
  }

  .head {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 6px;
  }

  .back {
    display: flex;
    align-items: center;
    gap: 4px;
    margin-left: -6px;
    padding: 0 9px 0 4px;
    height: calc(var(--ctl-size) - 6px);
    border-radius: var(--r-sm);
    font-size: 12.5px;
    font-weight: 500;
    color: var(--text-muted);
    transition:
      background var(--t-fast) var(--ease-out),
      color var(--t-fast) var(--ease-out),
      scale var(--t-fast) var(--ease-spring);
  }

  .back:hover {
    background: var(--bg-hover);
    color: var(--text);
  }

  .back:active {
    scale: var(--press-scale);
  }

  h1 {
    display: flex;
    align-items: center;
    gap: 10px;
    font-size: 24px;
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

  .blurb {
    margin: 0;
    max-width: 62ch;
    font-size: 12.5px;
    color: var(--text-muted);
  }

  .rows {
    display: flex;
    flex-direction: column;
    padding: 4px 20px 8px;
    border: 1px solid var(--border);
    border-radius: var(--r-md);
    background: var(--bg-surface);
    box-shadow: var(--shadow-1);
  }

  /* Separators live here rather than in SettingRow, for the same reason as in
     SettingsSection: a row does not know whether it has a predecessor, and
     Svelte prunes a sibling selector a component cannot match in its own
     template. */
  .rows > :global(* + *) {
    border-top: 1px solid var(--border);
  }

  /* `inert` already removes interaction; the fade is the visible half. */
  .rows.planned {
    opacity: 0.4;
  }

  /* No card, and the separators go with it: these children are their own
     surfaces and draw their own edges. */
  .rows.bare {
    display: flex;
    flex-direction: column;
    gap: 14px;
    padding: 0;
    border: 0;
    border-radius: 0;
    background: none;
    box-shadow: none;
  }

  .rows.bare > :global(* + *) {
    border-top: 0;
  }
</style>
