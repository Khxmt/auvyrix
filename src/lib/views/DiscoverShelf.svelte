<script lang="ts" generics="T">
  /** One titled row of tiles that scrolls sideways.
   *
   *  Not virtualized: a shelf is at most eighteen tiles, and their pictures
   *  are only fetched when they come into view. */

  import { t } from '../i18n/index.svelte';
  import type { Snippet } from 'svelte';
  import Icon from '../icons/Icon.svelte';

  interface Props {
    title: string;
    items: T[];
    key: (item: T) => string;
    tile: Snippet<[T, number]>;
    loading?: boolean;
    /** Stand-ins are round while loading, for a shelf of artists. */
    round?: boolean;
  }

  let { title, items, key, tile, loading = false, round = false }: Props = $props();

  let row = $state<HTMLDivElement | undefined>();
  let atStart = $state(true);
  let atEnd = $state(false);

  function measure() {
    if (!row) return;
    atStart = row.scrollLeft < 4;
    atEnd = row.scrollLeft + row.clientWidth > row.scrollWidth - 4;
  }

  $effect(() => {
    void items;
    if (!row) return;
    const watcher = new ResizeObserver(measure);
    watcher.observe(row);
    return () => watcher.disconnect();
  });

  function turn(direction: 1 | -1) {
    if (!row) return;
    const still =
      document.documentElement.dataset.motion === 'reduced' ||
      matchMedia('(prefers-reduced-motion: reduce)').matches;
    row.scrollBy({
      left: direction * row.clientWidth * 0.85,
      behavior: still ? 'auto' : 'smooth'
    });
  }
</script>

{#if items.length > 0 || loading}
  <section aria-label={title} aria-busy={loading}>
    <header>
      <h2>{title}</h2>
      {#if items.length > 0 && !(atStart && atEnd)}
        <button aria-label={t('discover.shelf.back', { title })} disabled={atStart} onclick={() => turn(-1)}>
          <Icon name="chevronLeft" size={16} />
        </button>
        <button aria-label={t('discover.shelf.more', { title })} disabled={atEnd} onclick={() => turn(1)}>
          <Icon name="chevronRight" size={16} />
        </button>
      {/if}
    </header>
    <div class="row" bind:this={row} onscroll={measure}>
      {#each items as item, index (key(item))}
        <div class="cell">{@render tile(item, index)}</div>
      {:else}
        {#each { length: 8 } as _, i (i)}
          <div class="cell"><div class="blank" class:round></div></div>
        {/each}
      {/each}
    </div>
  </section>
{/if}

<style>
  section {
    flex: none;
    min-width: 0;
  }

  header {
    display: flex;
    align-items: center;
    gap: 2px;
    min-height: 30px;
    margin-bottom: 8px;
  }

  h2 {
    flex: 1;
    font-size: 15px;
    font-weight: 600;
  }

  header button {
    width: 30px;
    height: 30px;
    display: grid;
    place-items: center;
    border-radius: var(--r-full);
    color: var(--text-muted);
    transition: background var(--t-fast) var(--ease-out);
  }

  header button:hover:not(:disabled) {
    background: var(--bg-hover);
    color: var(--text);
  }

  header button:disabled {
    opacity: 0.3;
  }

  /* The margin and padding cancel out: a tile that grows under the pointer
     would otherwise be cut off by the row's own edge. */
  .row {
    display: flex;
    gap: 16px;
    margin: -8px;
    padding: 8px;
    overflow: auto hidden;
    scrollbar-width: none;
  }

  .cell {
    flex: none;
    width: var(--art-tile-min, 168px);
    min-width: 0;
  }

  .blank {
    aspect-ratio: 1;
    margin-bottom: 38px;
    border-radius: var(--art-radius);
    background: var(--bg-elevated);
  }

  .blank.round {
    border-radius: var(--r-full);
  }
</style>
