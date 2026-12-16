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
    label?: string;
    padBottom?: number;
  }

  let {
    tracks,
    source,
    showArtwork = false,
    showArtist = true,
    label = 'Tracks',
    padBottom = 0
  }: Props = $props();

  const rowHeight = $derived(showArtwork ? 52 : 44);

  function play(index: number) {
    playlist.playList(
      source,
      tracks.map(itemOfTrack),
      index
    );
  }

  /** Disc and track number as one label, or a dash when the file carries
   *  neither. Blank would leave the column looking broken. */
  function trackLabel(track: LibraryTrack): string {
    if (track.track_no === null) return '–';
    return track.disc_no !== null && track.disc_no > 1
      ? `${track.disc_no}.${track.track_no}`
      : String(track.track_no);
  }

  /** Lossless depth where the file has one; lossy codecs report 0 bits and get
   *  their rate instead. */
  function formatLabel(track: LibraryTrack): string {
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
  items={tracks}
  {rowHeight}
  {padBottom}
  {label}
  key={(track) => String(track.id)}
>
  {#snippet row(track: LibraryTrack, index: number)}
    {@const active = player.track?.path === track.path}
    <button class="row" class:active class:art={showArtwork} onclick={() => play(index)}>
      <span class="num">
        {#if active}
          <Icon name={player.isPlaying ? 'pause' : 'play'} size={14} />
        {:else}
          {trackLabel(track)}
        {/if}
      </span>

      {#if showArtwork}
        <Artwork artworkId={track.artwork_id} size={38} />
      {/if}

      <span class="main">
        <span class="title truncate">{track.title}</span>
        {#if showArtist && track.artist}
          <span class="artist truncate">{track.artist}</span>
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
    width: 24px;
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
