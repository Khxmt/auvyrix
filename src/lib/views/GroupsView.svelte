<script lang="ts">
  /** Artists and Genres: the same screen twice.
   *
   *  Both are a sorted list of names with a track and album count, and both
   *  drill into the same detail screen, so they are one component with a
   *  `kind` rather than two files that would have to be kept identical. */

  import { untrack } from 'svelte';
  import { t, tn } from '../i18n/index.svelte';
  import Icon from '../icons/Icon.svelte';
  import VirtualList from '../VirtualList.svelte';
  import FastScroller from '../FastScroller.svelte';
  import LibraryHero from '../LibraryHero.svelte';
  import LibraryShell from './LibraryShell.svelte';
  import type { NamedGroup } from '../ipc';
  import { heroes } from '../stores/heroes.svelte';
  import { library } from '../stores/library.svelte';
  import { settings } from '../stores/settings.svelte';
  import { input } from '../stores/input.svelte';
  import { tokenPx } from '../tokens';
  import { letterAtIndex, letterOf, letterStops } from '../letters';

  interface Props {
    kind: 'artist' | 'genre';
  }

  let { kind }: Props = $props();

  let list = $state<VirtualList<NamedGroup> | undefined>();
  let firstVisible = $state(0);

  /** Same reasoning as `TrackList`: the row height comes from the skin's own
   *  token, so Mono and compact density tighten these rows too. The avatar
   *  disc sets the floor — a row shorter than the circle in it clips. */
  const rowHeight = $derived.by(() => {
    void settings.skin;
    void settings.density;
    void input.mode;
    return Math.max(tokenPx('--row-h', 36) + 18, 44);
  });

  const groups = $derived(kind === 'artist' ? library.artists : library.genres);
  const title = $derived(kind === 'artist' ? t('nav.artists') : t('nav.genres'));
  const noun = $derived(kind === 'artist' ? 'count.artists' : 'count.genres');

  $effect(() => {
    if (kind === 'artist') void library.ensureArtists();
    else void library.ensureGenres();
  });

  // Switching between Artists and Genres replaces the list under a scroll
  // position that belonged to the other one. A reload does the same thing
  // without the kind changing, so `generation` is read here too.
  $effect(() => {
    void kind;
    void library.generation;
    list?.reset();
  });

  $effect(() => {
    if (!settings.heroes.show || groups.length === 0) return;
    const [of, from] = [kind, groups];
    // Settling reads the picks it is about to change.
    untrack(() => void heroes.settle(of, from));
  });

  const stops = $derived(letterStops(groups.map((g) => g.name)));
  const activeLetter = $derived(letterAtIndex(stops, firstVisible));

  function open(group: NamedGroup) {
    void library.openSelection({ kind, name: group.name });
  }

  function counts(group: NamedGroup): string {
    const tracks = tn('count.tracks', group.track_count);
    if (group.album_count <= 0) return tracks;
    return tn('count.albumsAndTracks', group.album_count, { tracks });
  }
</script>

<LibraryShell {title} list={kind === 'artist' ? 'artists' : 'genres'} count={groups.length} {noun}>
  {#snippet browse()}
    {#snippet hero()}
      <LibraryHero {kind} />
    {/snippet}
    <div class="body">
      <VirtualList
        bind:this={list}
        bind:firstVisible
        items={groups}
        rowHeight={rowHeight}
        key={(group) => group.name}
        label={title}
        lead={settings.heroes.show ? hero : undefined}
      >
        {#snippet row(group: NamedGroup)}
          <button class="row" onclick={() => open(group)}>
            <span class="initial" aria-hidden="true">{letterOf(group.name)}</span>
            <span class="main">
              <span class="name truncate">{group.name}</span>
              <span class="meta truncate">{counts(group)}</span>
            </span>
            <Icon name="chevronRight" size={16} />
          </button>
        {/snippet}
      </VirtualList>

      <FastScroller
        {stops}
        active={activeLetter}
        onPick={(index) => list?.scrollToIndex(index)}
      />
    </div>
  {/snippet}
</LibraryShell>

<style>
  .body {
    flex: 1;
    min-height: 0;
    display: flex;
    gap: 6px;
  }

  .row {
    display: flex;
    align-items: center;
    gap: 13px;
    width: 100%;
    height: 100%;
    padding-inline: 10px;
    border-radius: var(--r-sm);
    text-align: left;
    color: var(--text-faint);
    transition:
      background var(--t-fast) var(--ease-out),
      color var(--t-fast) var(--ease-out);
  }

  .row:hover {
    background: var(--bg-hover);
    color: var(--text-muted);
  }

  .initial {
    flex: none;
    display: grid;
    place-items: center;
    width: 36px;
    height: 36px;
    border-radius: var(--r-full);
    background: var(--bg-elevated);
    font-family: var(--font-display);
    font-size: 15px;
    font-weight: 600;
    color: var(--text-muted);
  }

  .main {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .name {
    font-size: 13.5px;
    font-weight: 500;
    color: var(--text);
  }

  .meta {
    font-size: 11.5px;
  }
</style>
