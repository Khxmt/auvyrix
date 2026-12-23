<script lang="ts">
  /** A virtualized list of library tracks — every browse screen's rows.
   *
   *  **A single click selects; it does not play.** Browsing a library means
   *  moving through it, and a list that starts a song on every click makes
   *  the pointer dangerous: one stray click on the way to a scrollbar cuts
   *  off whatever was playing. Playing is a deliberate act — double-click,
   *  Enter, or Play from the right-click menu — and everything else a row can
   *  do (add to a playlist, open its tags) lives in that menu rather than
   *  behind a hover-only button.
   *
   *  **A finger's tap does play.** It scrolls by dragging, so there is no stray
   *  click to guard against, and it has no comfortable double-click to fall
   *  back on. Its menu is a long press, or the ⋮ each row shows for it.
   *
   *  Playing a row still makes this list what plays next: an album started at
   *  track three continues into track four. And playing the row that is
   *  *already* the engine's track continues it rather than restarting it —
   *  that rule lives in Rust (`play_or_resume` in `commands`), because only
   *  the engine knows what it is holding and where in it the listener is.
   *
   *  Selection is a property of this list, not of the app: it says which row
   *  the keyboard and the menu act on, and nothing else reads it. The playing
   *  row is marked separately and the two are often different rows. */

  import { t } from './i18n/index.svelte';
  import Icon from './icons/Icon.svelte';
  import Artwork from './Artwork.svelte';
  import VirtualList from './VirtualList.svelte';
  import ContextMenu, { type ContextAction } from './ContextMenu.svelte';
  import AddToPlaylistMenu from './AddToPlaylistMenu.svelte';
  import TrackInfoDialog from './player/TrackInfoDialog.svelte';
  import type { LibraryTrack } from './ipc';
  import { library } from './stores/library.svelte';
  import { player, formatTime } from './stores/player.svelte';
  import { playlist, itemOfTrack, type PlaylistItem } from './stores/playlist.svelte';
  import { settings } from './stores/settings.svelte';
  import { input } from './stores/input.svelte';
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
    label = t('track.list'),
    firstVisible = $bindable(0)
  }: Props = $props();

  let list = $state<VirtualList<LibraryTrack> | undefined>();

  /** The row a click has selected, by path. Null until something is clicked;
   *  a path rather than an index so it survives a re-sort of the same list. */
  let selected = $state<string | null>(null);

  /** The open right-click menu: where it was opened, on which row, and the
   *  row element itself — the anchor the add-to-playlist panel hangs off. */
  let menu = $state<{ x: number; y: number; index: number; anchor: HTMLElement } | null>(null);
  /** The add-to-playlist panel, opened from the menu. */
  let adding = $state<{ item: PlaylistItem; anchor: HTMLElement } | null>(null);
  /** Path whose tags are open in the info dialog. */
  let info = $state<string | null>(null);

  /** The row the menu is about, re-read from `tracks` rather than captured:
   *  the list can be re-sorted or reloaded under an open menu, and acting on
   *  a stale copy would act on a different song than the one named. */
  const menuTrack = $derived(menu === null ? null : (tracks[menu.index] ?? null));

  /** Whether the engine is holding this exact file. What makes Play read
   *  "Pause" or "Resume" — the engine's own answer, never inferred from the
   *  list's selection. */
  function isCurrent(track: LibraryTrack | null): boolean {
    return track !== null && player.track?.path === track.path;
  }

  const actions = $derived.by((): ContextAction<'play' | 'playlist' | 'info'>[] => {
    const track = menuTrack;
    const current = isCurrent(track);
    return [
      {
        value: 'play',
        label: current ? (player.isPlaying ? t('common.pause') : t('common.resume')) : t('common.play'),
        icon: current && player.isPlaying ? 'pause' : 'play',
        hint: current || input.mode === 'touch' ? undefined : t('common.doubleClick')
      },
      { value: 'playlist', label: t('track.addToPlaylist'), icon: 'playlist', divider: true },
      { value: 'info', label: t('track.info'), icon: 'info', divider: true }
    ];
  });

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
    void input.mode;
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

  /** Play the row at `index`, and make this list the queue behind it.
   *
   *  No special case for "this row is already playing": the command handles
   *  it, and a frontend that decided for itself would be guessing at engine
   *  state it only sees at 60 Hz. */
  function play(index: number) {
    const track = tracks[index];
    if (track === undefined) return;
    selected = track.path;
    playlist.playList(
      source,
      tracks.map(itemOfTrack),
      index
    );
  }

  /** The menu's Play entry: a toggle on the playing row, a play anywhere
   *  else. Pausing goes straight to the engine rather than through the queue —
   *  there is no list change to make, only a transport one. */
  function playOrToggle(index: number) {
    const track = tracks[index];
    if (track === undefined) return;
    if (isCurrent(track) && player.isPlaying) {
      player.pause();
      return;
    }
    play(index);
  }

  /** A mouse selects, a finger plays. See the note at the top. */
  function onRowClick(event: MouseEvent, index: number) {
    if (input.isTap(event)) playOrToggle(index);
    else if (!input.isTouch(event)) selected = tracks[index]?.path ?? null;
  }

  /** Not for a finger: its first tap has already played the row, and playing it
   *  again here would undo a pause. */
  function onRowDoubleClick(event: MouseEvent, index: number) {
    if (!input.isTouch(event)) play(index);
  }

  function openMenu(event: MouseEvent, index: number) {
    const track = tracks[index];
    if (track === undefined) return;
    // The app-wide handler has already cancelled WebView2's own menu; this
    // keeps the event from any outer list that wants its own.
    event.preventDefault();
    event.stopPropagation();
    input.menuOpened(event);
    selected = track.path;
    const anchor = event.currentTarget;
    if (!(anchor instanceof HTMLElement)) return;
    menu = { x: event.clientX, y: event.clientY, index, anchor };
  }

  function choose(value: 'play' | 'playlist' | 'info') {
    const open = menu;
    const track = menuTrack;
    menu = null;
    if (open === null || track === null) return;
    if (value === 'play') {
      playOrToggle(open.index);
      return;
    }
    if (value === 'playlist') {
      adding = { item: itemOfTrack(track), anchor: open.anchor };
      return;
    }
    info = track.path;
  }

  /** Enter plays the focused row; the click Enter would otherwise synthesise
   *  is cancelled, so the row is not merely re-selected. Space is left as the
   *  button's own activation, which selects. */
  function onRowKeyDown(event: KeyboardEvent, index: number) {
    if (event.key !== 'Enter') return;
    event.preventDefault();
    play(index);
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
    <div class="line">
      <button
        class="row"
        class:active
        class:picked={selected === track.path}
        class:art={showArtwork}
        aria-current={active ? 'true' : undefined}
        onclick={(event) => onRowClick(event, index)}
        ondblclick={(event) => onRowDoubleClick(event, index)}
        oncontextmenu={(event) => openMenu(event, index)}
        onkeydown={(event) => onRowKeyDown(event, index)}
      >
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
      {#if input.mode === 'touch'}
        <button
          class="more"
          onclick={(event) => openMenu(event, index)}
          aria-label={t('track.actions')}
          aria-haspopup="menu"
        >
          <Icon name="more" size={18} />
        </button>
      {/if}
    </div>
  {/snippet}
</VirtualList>

{#if menu !== null && menuTrack !== null}
  <ContextMenu
    x={menu.x}
    y={menu.y}
    items={actions}
    heading={menuTrack.title}
    label={t('track.actions')}
    onChoose={choose}
    onClose={() => (menu = null)}
  />
{/if}

{#if adding !== null}
  <AddToPlaylistMenu
    anchor={adding.anchor}
    item={adding.item}
    onClose={() => (adding = null)}
    onAdded={() => (adding = null)}
  />
{/if}

{#if info !== null}
  <TrackInfoDialog
    path={info}
    onClose={() => (info = null)}
    onSaved={(saved) => {
      library.refreshTrack(saved.path);
      // The queue copied this file's title and cover when the list was
      // played, so the rows the player paints from are corrected too.
      playlist.retitle(saved.path, saved.title, saved.artist, saved.artwork_id);
    }}
    getPosition={() => player.displayPosition}
    onArtworkApplied={() => {
      if (info !== null) library.refreshTrack(info);
    }}
  />
{/if}

<style>
  .line {
    display: flex;
    align-items: center;
    height: 100%;
  }

  .more {
    flex: none;
    display: grid;
    place-items: center;
    width: 44px;
    height: 100%;
    border-radius: var(--r-sm);
    color: var(--text-muted);
  }

  .row {
    display: flex;
    align-items: center;
    gap: 12px;
    flex: 1;
    min-width: 0;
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

  /* Selection is a quieter mark than playing: it says where the keyboard and
     the menu are pointing, not what is coming out of the speakers. An inset
     ring rather than a fill, so it reads on top of the playing row too. */
  .row.picked {
    background: var(--bg-hover);
    color: var(--text);
    box-shadow: inset 0 0 0 1px var(--border-strong);
  }

  .row.active.picked {
    background: var(--bg-selected);
    color: var(--accent);
    box-shadow: inset 0 0 0 1px var(--accent-glow);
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
