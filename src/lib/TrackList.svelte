<script lang="ts">
  /** A virtualized list of library tracks.
   *
   *  Clicking a row plays it *and* makes this list what plays next: an album
   *  opened and started at track three continues into track four, which is the
   *  only behaviour a listener would accept. The real queue is phase 6; until
   *  then the list on screen is the list that plays. */

  import Icon from './icons/Icon.svelte';
  import Artwork from './Artwork.svelte';
  import VirtualList from './VirtualList.svelte';
  import type { LibraryTrack } from './ipc';
  import { player, formatTime } from './stores/player.svelte';
  import { playlist, itemOfTrack } from './stores/playlist.svelte';
  import { settings } from './stores/settings.svelte';
  import { tokenPx } from './tokens';

  interface Props {
    tracks: LibraryTrack[];
    /** Where these came from, shown in the now-playing bar for an untagged
     *  file — an album name, an artist, or a search query. */
    source: string;
    /** Show a cover per row. Wanted where consecutive rows are from different
     *  records (search hits, a genre); noise inside one album. */
    showArtwork?: boolean;
    /** Show the per-track artist. Off inside an album, where it would repeat
     *  down the whole list. */
    showArtist?: boolean;
    /** Show the album the track is from, after the artist.
     *
     *  Wanted wherever the list runs across records — an artist's discography
     *  is ordered album by album and said so nowhere, so four releases read as
     *  one flat list of titles. Redundant inside one album, where it would
     *  repeat the heading on every row. */
    showAlbum?: boolean;
    label?: string;
    /** Index of the first visible row, for an alphabet strip to follow. */
    firstVisible?: number;
  }

  let {
    tracks,
    source,
    showArtwork = false,
    showArtist = true,
    showAlbum = false,
    label = 'Tracks',
    firstVisible = $bindable(0)
  }: Props = $props();

  let list = $state<VirtualList<LibraryTrack> | undefined>();

  /** Row height from the skin's own row token, not a constant.
   *
   *  `--row-h` is halved by the Mono skin and again by compact density, and
   *  the lists were the one place that never heard about it: a hard-coded 52
   *  left compact mode tightening every control on screen except the rows that
   *  take up most of it. Read rather than applied because the virtual list
   *  needs the number before layout. Re-read when the skin or the density
   *  changes, which is when the value changes. */
  const baseRow = $derived.by(() => {
    void settings.skin;
    void settings.density;
    return tokenPx('--row-h', 36);
  });

  // The extra is the row's own padding; a row with a cover needs a little more
  // than one without.
  const rowHeight = $derived(showArtwork ? baseRow + 14 : baseRow + 8);
  /** Cover edge, capped so a dense row cannot be shorter than its artwork. */
  const artSize = $derived(Math.min(38, rowHeight - 8));

  /** Put a row at the top of the viewport, for the alphabet strip. */
  export function scrollToIndex(index: number) {
    list?.scrollToIndex(index);
  }

  /** Back to the top, for when the list itself is replaced. */
  export function reset() {
    list?.reset();
  }

  function play(index: number) {
    playlist.playList(
      source,
      tracks.map(itemOfTrack),
      index
    );
  }

  /** Disc and track number as one label, or a dash when the file carries
   *  neither. Blank would leave the column looking broken.
   *
   *  The disc is prefixed on a multi-disc release and nowhere else. Keyed on
   *  `disc_total` first: a release of three discs numbers its first disc 1, and
   *  testing `disc_no > 1` alone left those tracks bare while discs 2 and 3
   *  were prefixed — which reads as one album with a stray numbering rather
   *  than as disc 1 of three. `disc_no > 1` is still honoured, for a file that
   *  declared which disc it is on but not how many there are.
   *
   *  The total is appended as `2/15` where the file declares one, which is what
   *  says whether a record is complete. A total that is absent, or smaller than
   *  the track number it supposedly counts, is not shown rather than shown
   *  wrong. */
  function trackLabel(track: LibraryTrack): string {
    if (track.track_no === null) return '–';
    const multiDisc =
      (track.disc_total !== null && track.disc_total > 1) ||
      (track.disc_no !== null && track.disc_no > 1);
    const number =
      multiDisc && track.disc_no !== null
        ? `${track.disc_no}.${track.track_no}`
        : String(track.track_no);
    return track.track_total !== null && track.track_total >= track.track_no
      ? `${number}/${track.track_total}`
      : number;
  }

  /** The row's second line: whichever of the artist and the album this list
   *  is showing, joined.
   *
   *  Empty when the file carries neither, so the row collapses to one line
   *  rather than reserving space for nothing — which is the ordinary case in a
   *  folder of untagged rips. */
  function secondary(track: LibraryTrack): string {
    const parts: string[] = [];
    if (showArtist && track.artist) parts.push(track.artist);
    if (showAlbum && track.album) parts.push(track.album);
    return parts.join(' · ');
  }

  /** Lossless depth where the file has one; lossy codecs report 0 bits and get
   *  their rate instead.
   *
   *  A row the library has no record of yet knows its container and nothing
   *  else, so it gets the codec alone rather than a rate of zero. */
  function formatLabel(track: LibraryTrack): string {
    if (track.sample_rate <= 0) return track.codec;
    const khz =
      track.sample_rate % 1000 === 0
        ? track.sample_rate / 1000
        : (track.sample_rate / 1000).toFixed(1);
    return track.bit_depth > 0
      ? `${track.codec} ${track.bit_depth}/${khz}`
      : `${track.codec} ${khz}k`;
  }
</script>

<VirtualList
  bind:this={list}
  bind:firstVisible
  items={tracks}
  {rowHeight}
  {label}
  key={(track) => String(track.id)}
>
  {#snippet row(track: LibraryTrack, index: number)}
    {@const active = player.track?.path === track.path}
    {@const second = secondary(track)}
    <button class="row" class:active class:art={showArtwork} onclick={() => play(index)}>
      <span class="num">
        {#if active}
          <Icon name={player.isPlaying ? 'pause' : 'play'} size={14} />
        {:else}
          {trackLabel(track)}
        {/if}
      </span>

      {#if showArtwork}
        <Artwork artworkId={track.artwork_id} size={artSize} />
      {/if}

      <span class="main">
        <span class="title truncate">{track.title}</span>
        {#if second}
          <span class="artist truncate">{second}</span>
        {/if}
      </span>

      <span class="format">{formatLabel(track)}</span>
      <span class="time">{track.duration > 0 ? formatTime(track.duration) : ''}</span>
    </button>
  {/snippet}
</VirtualList>

<style>
  .row {
    display: flex;
    align-items: center;
    gap: 12px;
    width: 100%;
    height: 100%;
    padding-inline: 10px;
    border-radius: var(--r-sm);
    text-align: left;
    color: var(--text-muted);
    transition:
      background var(--t-fast) var(--ease-out),
      color var(--t-fast) var(--ease-out);
  }

  .row:hover {
    background: var(--bg-hover);
    color: var(--text);
  }

  .row.active {
    background: var(--bg-selected);
    color: var(--accent);
  }

  .num {
    flex: none;
    display: grid;
    place-items: center;
    /* Wide enough for "12/15"; the column is fixed so rows stay aligned
       whether or not a file declared a total. */
    width: 38px;
    font-size: 11.5px;
    font-variant-numeric: tabular-nums;
    color: var(--text-faint);
  }

  .row.active .num {
    color: var(--accent);
  }

  .main {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 1px;
  }

  .title {
    font-size: 13.5px;
    font-weight: 500;
  }

  .artist {
    font-size: 11.5px;
    color: var(--text-faint);
  }

  .format {
    flex: none;
    padding: 2px 7px;
    border: 1px solid var(--border);
    border-radius: var(--r-xs);
    font-size: 10px;
    font-weight: 700;
    letter-spacing: 0.04em;
    text-transform: uppercase;
    color: var(--text-faint);
  }

  .time {
    flex: none;
    width: 46px;
    text-align: right;
    font-size: 11.5px;
    font-variant-numeric: tabular-nums;
    color: var(--text-faint);
  }

  /* The format badge is the first thing to go on a narrow window: the title
     and the length are what the row is for. */
  @media (width < 720px) {
    .format {
      display: none;
    }
  }
</style>
