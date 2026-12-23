<script lang="ts">
  /** The player's queue pane: what is queued, as text in columns.
   *
   *  A deliberately plain surface — no artwork, no row controls, no drag
   *  handles. The Queue screen (`views/QueueView.svelte`) is where the queue
   *  is *edited*; this is where it is *read*, without leaving the deck, so
   *  every pixel it spends goes on more rows rather than on repeating the
   *  cover already filling the screen behind it. Clicking a row plays it,
   *  which is the one edit a reader wants in the middle of a song.
   *
   *  Title, artist and time come off the queue row itself — Rust copied them
   *  in when the list was played. Album and year do not: a saved playlist and
   *  an imported m3u never had those columns to copy, so they are fetched
   *  from the library by path, in one query for the whole queue rather than
   *  one per row (`library_tracks_by_paths`). A file the scanner has never
   *  seen simply leaves those two cells empty, which is the honest answer. */

  import { t } from '../i18n/index.svelte';
  import VirtualList from '../VirtualList.svelte';
  import { ipc, IpcUnavailableError } from '../ipc';
  import { playlist, type PlaylistItem } from '../stores/playlist.svelte';
  import { formatTime } from '../stores/player.svelte';
  import { settings } from '../stores/settings.svelte';
  import { input } from '../stores/input.svelte';
  import { displayTitle } from '../display-title';
  import { tokenPx } from '../tokens';

  /** What the library knows about a queued file that the queue row does not. */
  interface Extra {
    album: string;
    year: number | null;
    /** Tagged track number, so the title reads without its leading number
     *  the way it does everywhere else (see `display-title.ts`). */
    trackNo: number | null;
  }

  /** Resolved rows, keyed by lower-cased path: the database matches paths
   *  `COLLATE NOCASE` and answers with the casing the scanner stored, which is
   *  not always the casing a queue played from Folders carries. */
  let extras = $state<Record<string, Extra>>({});

  /** Paths already asked about, lower-cased. Plain, not `$state`: it guards
   *  the fetch rather than feeding the render, and making it reactive would
   *  put the effect below in a loop with its own writes. */
  const asked = new Set<string>();

  /** Fill in the missing albums and years.
   *
   *  Driven by the queue rather than by what is on screen: the whole queue is
   *  one query and a few kilobytes of answer, where a per-window fetch would
   *  re-ask on every scroll and still show empty cells for the row under the
   *  pointer. Only paths never asked about are asked for, so a queue edit
   *  costs a query for the rows it added and nothing for the rest. */
  $effect(() => {
    const wanted = playlist.items
      .map((item) => item.path)
      .filter((path) => !asked.has(path.toLowerCase()));
    if (wanted.length === 0) return;

    for (const path of wanted) asked.add(path.toLowerCase());
    ipc
      .tracksByPaths(wanted)
      .then((rows) => {
        if (rows.length === 0) return;
        const fresh: Record<string, Extra> = {};
        for (const row of rows) {
          fresh[row.path.toLowerCase()] = {
            album: row.album,
            year: row.year,
            trackNo: row.track_no
          };
        }
        extras = { ...extras, ...fresh };
      })
      .catch((e) => {
        // Let a later open try again: nothing was learned, so nothing should
        // be remembered as learned.
        for (const path of wanted) asked.delete(path.toLowerCase());
        if (!(e instanceof IpcUnavailableError)) console.error('tracksByPaths failed', e);
      });
  });

  /** Row height from the skin's own row token, like the library lists — but
   *  tighter, because these rows carry one line of text and no cover. Read
   *  rather than applied: the virtual list needs the number before layout. */
  const baseRow = $derived.by(() => {
    void settings.skin;
    void settings.density;
    void input.mode;
    return tokenPx('--row-h', 36);
  });
  const rowHeight = $derived(Math.max(input.mode === 'touch' ? 40 : 22, baseRow - 6));

  let list = $state<VirtualList<PlaylistItem> | undefined>();

  /** The list this pane has already arrived in. `undefined` until the first
   *  arrival, and compared against `playlist.source`, which is null for a
   *  queue with no heading — so the first pass always counts as an arrival. */
  let arrivedIn: string | null | undefined;

  /** Follow the playing track.
   *
   *  A pane over the deck is read as "what is playing and what is next", so it
   *  arrives at the playing row when it opens and keeps it in view as the
   *  track changes — including the changes nobody clicked, a gapless advance
   *  or a loop.
   *
   *  Two moves, not one. *Arriving* — the pane opening, or the queue being
   *  replaced with a different list — anchors the playing row near the top,
   *  two rows of what just played above it. *Following* only scrolls when the
   *  row has left the viewport, and then by the least that brings it back:
   *  playing down a queue steps the highlight one row at a time, and
   *  re-anchoring on each of those would drag the listing out from under
   *  someone reading ahead once a song. */
  $effect(() => {
    const target = list;
    const index = playlist.index;
    const source = playlist.source;
    if (!target || index < 0) return;

    if (arrivedIn === source) {
      target.revealIndex(index);
    } else {
      arrivedIn = source;
      target.scrollToIndex(Math.max(0, index - 2));
    }
  });

  function extraFor(item: PlaylistItem): Extra | undefined {
    return extras[item.path.toLowerCase()];
  }

  /** What a reader who cannot see the columns is told. The visible row is five
   *  unlabelled cells, and the headings over them are decorative — a heading
   *  row above a virtual list is not a `<table>` header and announcing it
   *  would read as a stray row — so the row says its own fields in words. */
  function rowLabel(item: PlaylistItem, extra: Extra | undefined): string {
    const parts = [
      item.subtitle,
      extra?.album,
      extra?.year,
      // Guarded exactly as the cell is: a file whose length is not known
      // without decoding it must not be announced as nought seconds long.
      item.duration > 0 ? formatTime(item.duration) : ''
    ];
    const title = displayTitle(item.title, extra?.trackNo ?? null);
    return t('queue.playRow', { title, details: parts.filter(Boolean).join(', ') });
  }
</script>

<div class="queue" aria-label={t('queue.list')}>
  <!-- The column labels. A row of headings over a virtual list, not a
       `<table>`: the rows are keyed, windowed and absolutely positioned by
       the list, and a table would have to give that up to keep its own
       layout. The rows carry the same grid, so the columns line up. -->
  <div class="head grid" aria-hidden="true">
    <span>{t('field.title')}</span>
    <span>{t('field.artist')}</span>
    <span class="album">{t('field.album')}</span>
    <span class="year">{t('field.year')}</span>
    <span class="time">{t('field.time')}</span>
  </div>

  {#if playlist.items.length === 0}
    <p class="empty">{t('queue.nothingQueued')}</p>
  {:else}
    <VirtualList
      bind:this={list}
      items={playlist.items}
      {rowHeight}
      label={t('queue.list')}
      key={(item: PlaylistItem, index: number) => `${item.path}#${index}`}
    >
      {#snippet row(item: PlaylistItem, index: number)}
        {@const current = index === playlist.index}
        {@const extra = extraFor(item)}
        <button
          class="row grid"
          class:current
          aria-current={current ? 'true' : undefined}
          aria-label={rowLabel(item, extra)}
          title={item.path}
          onclick={() => playlist.playAt(index)}
        >
          <span class="truncate">{displayTitle(item.title, extra?.trackNo ?? null)}</span>
          <span class="truncate quiet">{item.subtitle}</span>
          <span class="album truncate quiet">{extra?.album ?? ''}</span>
          <span class="year quiet">{extra?.year ?? ''}</span>
          <span class="time quiet">{item.duration > 0 ? formatTime(item.duration) : ''}</span>
        </button>
      {/snippet}
    </VirtualList>
  {/if}
</div>

<style>
  /* No surface of its own, like the lyrics viewer beside it: the cover may be
     reaching right up to this text, and a card behind it would box off a
     listing that belongs to the deck. One rule under the headings is all the
     separation a column layout needs. */
  .queue {
    display: flex;
    flex-direction: column;
    min-width: 0;
    min-height: 0;
    height: 100%;
    overflow-x: hidden;
    /* The pane measures *itself*, which is what lets one component serve both
       placements: the same listing is 1100px wide in the band under the
       artwork and 300 standing against the rail, and which columns fit is a
       fact about the pane, not about the window. Window media queries got
       that wrong in exactly the case the side placement makes common — a wide
       window with a narrow pane in it. */
    container-type: inline-size;
  }

  /* One grid, declared once, worn by the headings and by every row — the
     columns cannot drift apart because there is only one definition of
     them. The two fixed columns are numbers: sized for "2024" and "1:04:32",
     right-aligned and tabular, so the digits line up down the pane. */
  .grid {
    display: grid;
    /* Year is four digits and time is at most "1:04:32"; both are fixed so the
       digits line up down the pane however the flexible columns divide what is
       left. */
    grid-template-columns: minmax(0, 2.2fr) minmax(0, 1.5fr) minmax(0, 1.7fr) 38px 52px;
    align-items: center;
    gap: 8px;
    width: 100%;
    padding-inline: 8px;
    text-align: left;
  }

  .head {
    flex: none;
    padding-bottom: 5px;
    border-bottom: 1px solid var(--border);
    font-size: 10.5px;
    font-weight: 700;
    letter-spacing: 0.07em;
    text-transform: uppercase;
    color: var(--text-faint);
  }

  .row {
    height: 100%;
    border-radius: var(--r-sm);
    font-size: 12.5px;
    color: var(--text);
    transition:
      background var(--t-fast) var(--ease-out),
      color var(--t-fast) var(--ease-out);
  }

  .row:hover {
    background: var(--bg-hover);
  }

  .row.current {
    background: var(--bg-selected);
    color: var(--accent);
  }

  .quiet {
    color: var(--text-faint);
  }

  /* The playing row is accent throughout rather than accent plus grey: it is
     one row of text, and half-lighting it would read as two. */
  .row.current .quiet {
    color: var(--accent);
  }

  .year,
  .time {
    text-align: right;
    font-variant-numeric: tabular-nums;
  }

  .empty {
    flex: none;
    margin: 14px 0 0;
    padding-inline: 8px;
    font-size: 12.5px;
    color: var(--text-faint);
  }

  /* A narrow pane drops columns rather than squeezing them: an album title in
     a 30px cell is a column that costs width and says nothing. Year goes
     first — it is the one cell a reader can live without — then the album, and
     the pane bottoms out as title, artist and time, which is the listing a
     now-playing bar would give. Measured against the pane, so the band under
     the artwork keeps all five columns on any window the deck itself fits
     in. */
  @container (width < 400px) {
    .grid {
      grid-template-columns: minmax(0, 2.2fr) minmax(0, 1.5fr) minmax(0, 1.7fr) 52px;
    }

    .year {
      display: none;
    }
  }

  @container (width < 330px) {
    .grid {
      grid-template-columns: minmax(0, 2.2fr) minmax(0, 1.5fr) 52px;
    }

    .album {
      display: none;
    }
  }
</style>
