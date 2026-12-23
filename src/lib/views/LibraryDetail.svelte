<script lang="ts">
  /** What one album, artist or genre holds.
   *
   *  One screen for all three because the shape is the same: a heading, a
   *  cover, and the tracks. What differs is only what the cover is taken from
   *  and whether a discography grid sits above the list. */

  import { t, tn } from '../i18n/index.svelte';
  import Icon from '../icons/Icon.svelte';
  import Artwork from '../Artwork.svelte';
  import TrackList from '../TrackList.svelte';
  import type { Album } from '../ipc';
  import { library, selectionTitle, type Selection } from '../stores/library.svelte';
  import { playlist, itemOfTrack } from '../stores/playlist.svelte';
  import { formatTime } from '../stores/player.svelte';
  import { ui } from '../stores/ui.svelte';
  import { captureOrigin, playSharedArt } from '../shared-art';

  interface Props {
    selection: Selection;
  }

  let { selection }: Props = $props();

  let artEl = $state<HTMLDivElement | undefined>();

  /** An album's cover is its first track's. Taken from the tracks rather than
   *  from the grid row that was clicked, so the same album shows the same
   *  cover whether it was reached from Albums, from an artist, or from a
   *  search hit.
   *
   *  Until those tracks arrive the cover the tile was showing stands in. The
   *  shared-element transition is flying that exact picture here, and without
   *  the stand-in it landed on a placeholder and swapped to the art a frame
   *  later — which is the one moment on this screen anybody is watching. */
  const artworkId = $derived(
    library.tracks.find((t) => t.artwork_id !== null)?.artwork_id ??
      (selection.kind === 'album' ? (selection.artworkId ?? null) : null)
  );

  const totalSeconds = $derived(library.tracks.reduce((sum, t) => sum + t.duration, 0));

  /** Second line under the heading: who it is by, how much there is.
   *
   *  While the query is in flight there is nothing truthful to count — the
   *  rows are deliberately cleared so the previous record's tracks are not
   *  shown under this one's name — so it says so rather than claiming zero. */
  const subtitle = $derived.by(() => {
    const parts = selection.kind === 'album' ? [selection.artist] : [];
    if (library.tracksLoading && library.tracks.length === 0) {
      parts.push(t('common.loading'));
    } else {
      const count = library.tracks.length;
      parts.push(tn('count.tracks', count));
      if (totalSeconds > 0) parts.push(formatTime(totalSeconds));
    }
    return parts.filter(Boolean).join(' · ');
  });

  const kindLabel = $derived(
    selection.kind === 'album' ? t('field.album') : selection.kind === 'artist' ? t('field.artist') : t('field.genre')
  );

  const fallbackIcon = $derived(
    selection.kind === 'artist' ? 'artist' : selection.kind === 'genre' ? 'genre' : 'album'
  );

  // An artist screen also shows the discography above the track list.
  $effect(() => {
    if (selection.kind === 'artist') library.loadArtistAlbums(selection.name);
  });

  function playAll() {
    if (library.tracks.length === 0) return;
    playlist.playList(selectionTitle(selection), library.tracks.map(itemOfTrack), 0);
  }

  /** Open the player, growing its hero out of this cover. */
  function openPlayer() {
    ui.openPlayer(captureOrigin(artEl));
  }

  function openAlbum(album: Album, event: MouseEvent) {
    // Measured from the mini tile that was clicked, so the header cover grows
    // out of it exactly as it does from the album grid.
    ui.detailArtOrigin = captureOrigin(
      (event.currentTarget as HTMLElement).querySelector('[data-artwork]')
    );
    // `drillInto`, not `openSelection`: this record replaces the artist's
    // screen in place, and Back has to return to the artist rather than to the
    // browse list the artist was reached from.
    void library.drillInto({
      kind: 'album',
      album: album.album,
      artist: album.artist,
      artworkId: album.artwork_id
    });
  }

  /** Escape goes back one step, the same as the control in the header.
   *
   *  A window listener, following `SettingsPage`: this screen is not a focus
   *  trap, so a keypress with the track list focused still has to reach it. The
   *  player is modal and owns Escape while it is open — `inert` does not stop a
   *  window listener firing, so without the guard one press would close the
   *  player *and* drop out of the record behind it. */
  function onKeyDown(e: KeyboardEvent) {
    if (e.key !== 'Escape' || ui.playerOpen) return;
    library.back();
    e.preventDefault();
  }

  /** Grow this cover out of the tile that opened it. Reads `selection` so it
   *  runs again when the screen switches records — an album reached from the
   *  discography strip replaces this one without remounting. */
  $effect(() => {
    void selection;
    playSharedArt(artEl, ui.detailArtOrigin);
    ui.detailArtOrigin = null;
  });
</script>

<svelte:window onkeydown={onKeyDown} />

<div class="detail">
  <header class="head">
    <button class="back" onclick={() => library.back()} aria-label={t('common.back')}>
      <Icon name="chevronLeft" size={18} />
    </button>

    <button
      class="cover"
      onclick={openPlayer}
      disabled={library.tracks.length === 0}
      title={t('player.open')}
      aria-label={t('player.open')}
    >
      <div bind:this={artEl}>
        <Artwork {artworkId} size={132} fallback={fallbackIcon} radius="var(--r-md)" />
      </div>
    </button>

    <div class="title">
      <p class="kind">{kindLabel}</p>
      <h1 class="truncate">{selectionTitle(selection)}</h1>
      <p class="sub truncate">{subtitle}</p>

      <div class="actions">
        <button class="play" onclick={playAll} disabled={library.tracks.length === 0}>
          <Icon name="play" size={15} />
          <span>{t('common.play')}</span>
        </button>
      </div>
    </div>
  </header>

  {#if selection.kind === 'artist' && library.artistAlbums.length > 1}
    <section class="discography" aria-label={t('nav.albums')}>
      <p class="heading">{tn('count.albums', library.artistAlbums.length)}</p>
      <div class="strip">
        {#each library.artistAlbums as album (`${album.album}\u0000${album.artist}`)}
          <button class="mini" onclick={(e) => openAlbum(album, e)}>
            <Artwork artworkId={album.artwork_id} size={104} />
            <span class="mini-title truncate">{album.album}</span>
            <span class="mini-year">{album.year ?? '—'}</span>
          </button>
        {/each}
      </div>
    </section>
  {/if}

  {#if library.tracksTruncated}
    <p class="note">
      {t('library.truncated', { count: library.tracks.length })}
    </p>
  {/if}

  {#if library.tracksLoading && library.tracks.length === 0}
    <p class="note">{t('common.loading')}</p>
  {:else if library.tracks.length === 0}
    <p class="note">{t('library.nothingHere')}</p>
  {:else}
    <TrackList
      tracks={library.tracks}
      source={selectionTitle(selection)}
      showArtwork={selection.kind !== 'album'}
      showArtist={selection.kind !== 'album'}
      showAlbum={selection.kind !== 'album'}
      label={t('library.tracksOf', { name: selectionTitle(selection) })}
    />
  {/if}
</div>

<style>
  .detail {
    display: flex;
    flex-direction: column;
    height: 100%;
    min-height: 0;
    padding: 18px 24px 0;
    gap: 14px;
    animation: rise var(--t-med) var(--ease-out);
  }

  /* Opacity only, deliberately: this screen's cover is a FLIP target, and
     a translating entrance moves the measured destination while the FLIP
     is flying to it. The shared-element motion is the movement here. */
  @keyframes rise {
    from {
      opacity: 0;
    }
    to {
      opacity: 1;
    }
  }

  .head {
    flex: none;
    display: flex;
    align-items: flex-end;
    gap: 16px;
  }

  .back {
    flex: none;
    display: grid;
    place-items: center;
    width: var(--ctl-size);
    height: var(--ctl-size);
    align-self: center;
    border-radius: var(--ctl-radius);
    color: var(--text-muted);
    transition:
      background var(--t-fast) var(--ease-out),
      scale var(--t-fast) var(--ease-spring);
  }

  .back:hover {
    background: var(--bg-hover);
    color: var(--text);
  }

  .back:active {
    scale: var(--press-scale);
  }

  .cover {
    flex: none;
    border-radius: var(--r-md);
    box-shadow: var(--shadow-2);
    transition: scale var(--t-med) var(--ease-spring);
  }

  .cover:hover:not(:disabled) {
    scale: 1.02;
  }

  .cover:disabled {
    cursor: default;
  }

  .title {
    flex: 1;
    min-width: 0;
  }

  .kind {
    margin: 0 0 2px;
    font-size: 10.5px;
    font-weight: 700;
    letter-spacing: 0.08em;
    text-transform: uppercase;
    color: var(--accent);
  }

  h1 {
    font-family: var(--font-display);
    font-size: 27px;
    line-height: 1.15;
  }

  .sub {
    margin: 4px 0 0;
    font-size: 12.5px;
    color: var(--text-muted);
  }

  .actions {
    display: flex;
    gap: 8px;
    margin-top: 12px;
  }

  .play {
    display: flex;
    align-items: center;
    gap: 7px;
    padding: 0 16px;
    height: var(--ctl-size);
    border-radius: var(--r-full);
    background: var(--accent);
    color: var(--on-accent);
    font-size: 12.5px;
    font-weight: 600;
    transition: scale var(--t-fast) var(--ease-spring);
  }

  .play:active:not(:disabled) {
    scale: var(--press-scale);
  }

  .play:disabled {
    opacity: 0.4;
    cursor: default;
  }

  /* --- discography strip --- */

  .discography {
    flex: none;
  }

  .heading {
    margin: 0 0 8px;
    font-size: 10.5px;
    font-weight: 700;
    letter-spacing: 0.08em;
    text-transform: uppercase;
    color: var(--text-faint);
  }

  .strip {
    display: flex;
    gap: 14px;
    overflow-x: auto;
    padding-bottom: 6px;
  }

  .mini {
    flex: none;
    width: 104px;
    display: flex;
    flex-direction: column;
    gap: 5px;
    text-align: left;
    transition: scale var(--t-fast) var(--ease-spring);
  }

  .mini:hover {
    scale: 1.03;
  }

  .mini-title {
    font-size: 11.5px;
    font-weight: 500;
    color: var(--text);
  }

  .mini-year {
    font-size: 10.5px;
    color: var(--text-faint);
  }

  .note {
    flex: none;
    margin: 0;
    padding: 9px 12px;
    border-radius: var(--r-sm);
    background: var(--bg-surface);
    font-size: 12.5px;
    color: var(--text-muted);
  }
</style>
