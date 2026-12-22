<script lang="ts">
  /** Saved playlists and the custom playlist editor.
   *
   *  A playlist is the queue saved under a name (`playlist_tracks`, schema
   *  v6): it keeps the display fields it was saved with, so it plays files
   *  outside every indexed folder, and it round-trips through m3u/pls for
   *  the players that were here first. Playing one makes it the queue —
   *  the header of the queue view then says its name.
   *
   *  The screen has two tabs. **Saved** keeps the create-from-queue and
   *  import/export workflow. **Custom playlist** is the editable view: pick
   *  any saved playlist or create a new empty one, then add songs from the
   *  library or the current queue, delete individual entries, move them up
   *  and down, or sort by title, artist or length. Every edit goes through a
   *  Rust command and renders the saved order returned by it, so the view
   *  never guesses what the database holds. Because custom playlists share
   *  the playlist tables, the 3-dot add-to-playlist menu can also fill one
   *  from anywhere in the app. */

  import Icon from '../icons/Icon.svelte';
  import PlaylistMosaic from './PlaylistMosaic.svelte';
  import ConfirmDialog from '../ConfirmDialog.svelte';
  import ContextMenu, { type ContextAction } from '../ContextMenu.svelte';
  import AddToPlaylistMenu from '../AddToPlaylistMenu.svelte';
  import TrackInfoDialog from '../player/TrackInfoDialog.svelte';
  import {
    ipc,
    IpcUnavailableError,
    type LibraryTrack,
    type PlaylistSortKey,
    type PlaylistSummary,
    type QueueItem
  } from '../ipc';
  import { library } from '../stores/library.svelte';
  import { playlist, itemOfTrack } from '../stores/playlist.svelte';
  import { player, formatTime } from '../stores/player.svelte';
  import { toast } from '../stores/toast.svelte';

  type Tab = 'saved' | 'custom';
  type Layout = 'list' | 'grid';

  // Enough random covers for both mosaics to slide through every one: two
  // full grid pages of nine, which the list mosaic walks as pages of four.
  const COVER_LIMIT = 18;

  const sortOptions: { value: PlaylistSortKey; label: string }[] = [
    { value: 'title', label: 'Title' },
    { value: 'artist', label: 'Artist' },
    { value: 'duration', label: 'Length' }
  ];

  let activeTab = $state<Tab>('saved');
  let savedTab = $state<HTMLButtonElement | undefined>(undefined);
  let customTab = $state<HTMLButtonElement | undefined>(undefined);

  let lists = $state<PlaylistSummary[]>([]);
  let loaded = $state(false);
  let error = $state<string | null>(null);
  let pickers = $state(true);
  let layout = $state<Layout>('grid');
  let artworks = $state<Record<number, string[]>>({});
  let artworkToken = 0;
  let createName = $state('');
  let selected = $state<number | null>(null);
  let selectedTracks = $state<QueueItem[]>([]);
  let pendingDelete = $state<{
    summary: PlaylistSummary;
    busy: boolean;
    error: string | null;
  } | null>(null);

  // --- custom playlist editor ---------------------------------------------
  let editingId = $state<number | null>(null);
  let editingTracks = $state<QueueItem[]>([]);
  let editingLoading = $state(false);
  let editBusy = $state(false);
  let editLoadToken = 0;
  let customName = $state('');
  let sortKey = $state<PlaylistSortKey>('title');
  let sortDesc = $state(false);
  let searchQuery = $state('');
  let searchResults = $state<LibraryTrack[]>([]);
  let searching = $state(false);

  const editingSummary = $derived(lists.find((list) => list.id === editingId) ?? null);
  const editingDuration = $derived(
    editingTracks.reduce((sum, track) => sum + track.duration, 0)
  );

  // This screen is not inside `LibraryShell`, so nothing else polls the scan
  // while it is the view: without a watcher here, `generation` would never
  // move and the reload below would never fire. One watcher per mounted
  // screen, torn down with it — the views are exclusive, so this never runs
  // alongside the shell's.
  $effect(() => library.watchScan());

  // `library.generation` is read so the page reloads itself when a scan
  // finishes or a folder is added or removed: a playlist's songs can gain
  // covers (or lose them to a re-tag) without the playlist itself changing,
  // and the mosaic would otherwise keep showing the covers that existed when
  // the screen was opened until it was navigated away from and back.
  $effect(() => {
    void library.generation;
    void load();
    ipc
      .filePickerAvailable()
      .then((ok) => (pickers = ok))
      .catch(() => (pickers = false));
  });

  // Library search for adding songs, debounced while the query changes. The
  // cleanup cancels the pending timer and ignores a response that arrives
  // after the input moved on.
  $effect(() => {
    const query = searchQuery.trim();
    if (query === '') {
      searchResults = [];
      searching = false;
      return;
    }
    let cancelled = false;
    searching = true;
    const timer = setTimeout(() => {
      ipc
        .searchLibrary(query, 25)
        .then((rows) => {
          if (cancelled || searchQuery.trim() !== query) return;
          searchResults = rows;
        })
        .catch((e) => {
          if (cancelled || e instanceof IpcUnavailableError) return;
          report('could not search the library', e);
        })
        .finally(() => {
          if (!cancelled && searchQuery.trim() === query) searching = false;
        });
    }, 180);
    return () => {
      cancelled = true;
      clearTimeout(timer);
    };
  });

  async function load() {
    try {
      lists = await ipc.playlistList();
      loaded = true;
      void loadArtworks();
      if (editingId !== null && !lists.some((list) => list.id === editingId)) {
        editingId = null;
        editingTracks = [];
        searchResults = [];
      }
    } catch (e) {
      if (e instanceof IpcUnavailableError) {
        loaded = true;
        return;
      }
      error = `could not list playlists: ${e instanceof Error ? e.message : String(e)}`;
      loaded = true;
    }
  }

  /** Read the random cover keys for every saved playlist. A stale answer from
   *  before the latest list reload is dropped so a deleted playlist cannot
   *  come back through a late reply. */
  async function loadArtworks() {
    const token = ++artworkToken;
    const ids = lists.filter((list) => list.track_count > 0).map((list) => list.id);
    if (ids.length === 0) {
      artworks = {};
      return;
    }
    const entries = await Promise.all(
      ids.map(async (id) => {
        try {
          return [id, await ipc.playlistArtworks(id, COVER_LIMIT)] as const;
        } catch (e) {
          if (!(e instanceof IpcUnavailableError)) console.error('playlist_artworks failed', e);
          return [id, []] as const;
        }
      })
    );
    if (token === artworkToken) {
      artworks = Object.fromEntries(entries);
    }
  }

  
  function report(what: string, e: unknown) {
    if (e instanceof IpcUnavailableError) return;
    toast.error(`${what}: ${e instanceof Error ? e.message : String(e)}`);
  }

  function selectTab(next: Tab, focus = false) {
    if (next !== activeTab) error = null;
    activeTab = next;
    if (focus) {
      queueMicrotask(() => (next === 'saved' ? savedTab : customTab)?.focus());
    }
    if (next === 'custom' && editingId === null && lists[0]) {
      void selectCustom(lists[0].id);
    }
  }

  function onTabKeyDown(event: KeyboardEvent) {
    if (
      event.key !== 'ArrowRight' &&
      event.key !== 'ArrowLeft' &&
      event.key !== 'Home' &&
      event.key !== 'End'
    ) {
      return;
    }
    event.preventDefault();
    let next: Tab = activeTab === 'saved' ? 'custom' : 'saved';
    if (event.key === 'Home') next = 'saved';
    if (event.key === 'End') next = 'custom';
    selectTab(next, true);
  }

  async function createFromQueue() {
    const name = createName.trim();
    if (!name || playlist.items.length === 0) return;
    try {
      await ipc.playlistCreate(name, playlist.items);
      createName = '';
      error = null;
      toast.success(`Saved queue as “${name}”`);
      await load();
    } catch (e) {
      report('could not create the playlist', e);
    }
  }

  async function importFile() {
    if (!pickers) return;
    try {
      const path = await ipc.pickFile();
      if (path === null) return;
      const summary = await ipc.playlistImportFile(path);
      error = null;
      toast.success(`Imported “${summary.name}”`);
      await load();
      await open(summary.id);
    } catch (e) {
      report('could not import that file', e);
    }
  }

  async function open(id: number) {
    if (selected === id) {
      selected = null;
      selectedTracks = [];
      return;
    }
    try {
      selectedTracks = await ipc.playlistTracks(id);
      selected = id;
      error = null;
    } catch (e) {
      report('could not open the playlist', e);
    }
  }

  // --- track rows ---------------------------------------------------------
  //
  // The same contract as `TrackList`: a click selects, a double-click plays,
  // and everything else a row can do is on the right-click menu. A playlist is
  // a list to move through like any other, and a stray click in it must not
  // cut off what is playing.

  type RowAction = 'play' | 'playlist' | 'info';

  /** Selected row, as playlist id and position — a playlist can hold the same
   *  file twice, so the path alone does not name a row. */
  let pickedRow = $state<{ id: number; index: number } | null>(null);
  let rowMenu = $state<{
    x: number;
    y: number;
    id: number;
    index: number;
    anchor: HTMLElement;
  } | null>(null);
  let rowAdding = $state<{ item: QueueItem; anchor: HTMLElement } | null>(null);
  let rowInfo = $state<string | null>(null);

  /** The row the menu is about, re-read rather than captured: the open
   *  playlist can be re-sorted or reloaded under the menu. */
  const menuRow = $derived(
    rowMenu === null || rowMenu.id !== selected ? null : (selectedTracks[rowMenu.index] ?? null)
  );

  /** Name of the playlist whose tracks are open, for comparing against what
   *  the queue says it is playing. */
  const currentName = $derived(lists.find((list) => list.id === selected)?.name ?? null);

  const rowActions = $derived.by((): ContextAction<RowAction>[] => {
    const current =
      rowMenu !== null && playlist.source === currentName && playlist.index === rowMenu.index;
    return [
      {
        value: 'play',
        label: current ? (player.isPlaying ? 'Pause' : 'Resume') : 'Play',
        icon: current && player.isPlaying ? 'pause' : 'play',
        hint: current ? undefined : 'Double-click'
      },
      { value: 'playlist', label: 'Add to playlist…', icon: 'playlist', divider: true },
      { value: 'info', label: 'Song information & tags…', icon: 'info', divider: true }
    ];
  });

  function openRowMenu(event: MouseEvent, id: number, index: number) {
    event.preventDefault();
    event.stopPropagation();
    pickedRow = { id, index };
    const anchor = event.currentTarget;
    if (!(anchor instanceof HTMLElement)) return;
    rowMenu = { x: event.clientX, y: event.clientY, id, index, anchor };
  }

  function chooseRowAction(value: RowAction) {
    const open = rowMenu;
    const track = menuRow;
    rowMenu = null;
    if (open === null || track === null) return;
    if (value === 'play') {
      const current = playlist.source === currentName && playlist.index === open.index;
      if (current && player.isPlaying) {
        player.pause();
        return;
      }
      void play(open.id, open.index);
      return;
    }
    if (value === 'playlist') {
      rowAdding = {
        item: {
          path: track.path,
          title: track.title,
          subtitle: track.subtitle,
          artwork_id: track.artwork_id,
          duration: track.duration
        },
        anchor: open.anchor
      };
      return;
    }
    rowInfo = track.path;
  }

  function onRowKeyDown(event: KeyboardEvent, id: number, index: number) {
    if (event.key !== 'Enter') return;
    event.preventDefault();
    void play(id, index);
  }

  async function play(id: number, index?: number) {
    try {
      playlist.apply(await ipc.playlistPlay(id, index));
      error = null;
      const track = index === undefined ? undefined : selectedTracks[index];
      const label = track?.title ?? lists.find((list) => list.id === id)?.name ?? 'playlist';
      toast.info(`Playing “${label}”`);
    } catch (e) {
      report('could not play the playlist', e);
    }
  }

  async function exportPlaylist(summary: PlaylistSummary) {
    if (!pickers) return;
    try {
      const path = await ipc.pickSaveFile(`${summary.name}.m3u`);
      if (path === null) return;
      await ipc.playlistExport(summary.id, path);
      error = null;
      toast.success(`Exported “${summary.name}” to ${path}`);
    } catch (e) {
      report('could not export the playlist', e);
    }
  }

  function askDelete(summary: PlaylistSummary) {
    pendingDelete = { summary, busy: false, error: null };
  }

  async function confirmDelete() {
    const pending = pendingDelete;
    if (!pending || pending.busy) return;
    pendingDelete = { ...pending, busy: true, error: null };
    try {
      await ipc.playlistDelete(pending.summary.id);
      if (selected === pending.summary.id) {
        selected = null;
        selectedTracks = [];
      }
      if (editingId === pending.summary.id) {
        editingId = null;
        editingTracks = [];
        editingLoading = false;
        searchResults = [];
      }
      error = null;
      pendingDelete = null;
      toast.success(`Deleted playlist “${pending.summary.name}”`);
      await load();
      if (activeTab === 'custom' && editingId === null && lists[0]) {
        void selectCustom(lists[0].id);
      }
    } catch (e) {
      if (e instanceof IpcUnavailableError) {
        pendingDelete = null;
        return;
      }
      pendingDelete = {
        summary: pending.summary,
        busy: false,
        error: `could not delete the playlist: ${e instanceof Error ? e.message : String(e)}`
      };
    }
  }

  function date(seconds: number): string {
    return seconds > 0
      ? new Date(seconds * 1000).toLocaleDateString(undefined, {
          year: 'numeric',
          month: 'short',
          day: 'numeric'
        })
      : '';
  }

  // --- custom playlist editor ---------------------------------------------

  async function selectCustom(id: number | null) {
    editLoadToken += 1;
    const token = editLoadToken;
    if (id === null) {
      editingId = null;
      editingTracks = [];
      editingLoading = false;
      return;
    }
    editingId = id;
    editingTracks = [];
    editingLoading = true;
    error = null;
    try {
      const tracks = await ipc.playlistTracks(id);
      if (token === editLoadToken && editingId === id) editingTracks = tracks;
    } catch (e) {
      if (token === editLoadToken) report('could not open the playlist', e);
    } finally {
      if (token === editLoadToken) editingLoading = false;
    }
  }

  async function createCustom() {
    const name = customName.trim();
    if (!name || editBusy) return;
    editBusy = true;
    try {
      const id = await ipc.playlistCreate(name, []);
      customName = '';
      error = null;
      toast.success(`Created custom playlist “${name}”`);
      await load();
      activeTab = 'custom';
      await selectCustom(id);
    } catch (e) {
      report('could not create the playlist', e);
    } finally {
      editBusy = false;
    }
  }

  async function addQueueToCustom() {
    const id = editingId;
    if (id === null || editBusy || playlist.items.length === 0) return;
    editBusy = true;
    const count = playlist.items.length;
    try {
      await ipc.playlistAdd(id, playlist.items);
      const tracks = await ipc.playlistTracks(id);
      if (editingId === id) editingTracks = tracks;
      await load();
      error = null;
      toast.success(`Added ${count} ${count === 1 ? 'track' : 'tracks'} from the queue`);
    } catch (e) {
      report('could not add the queue to the playlist', e);
    } finally {
      editBusy = false;
    }
  }

  async function addSearchTrack(track: LibraryTrack) {
    const id = editingId;
    if (id === null || editBusy) return;
    editBusy = true;
    try {
      await ipc.playlistAdd(id, [itemOfTrack(track)]);
      const tracks = await ipc.playlistTracks(id);
      if (editingId === id) editingTracks = tracks;
      await load();
      error = null;
      toast.success(`Added “${track.title}”`);
    } catch (e) {
      report('could not add the track', e);
    } finally {
      editBusy = false;
    }
  }

  async function removeCustomTrack(index: number, track: QueueItem) {
    const id = editingId;
    if (id === null || editBusy) return;
    editBusy = true;
    const name = editingSummary?.name ?? 'playlist';
    try {
      const tracks = await ipc.playlistRemoveTrack(id, index);
      if (editingId === id) editingTracks = tracks;
      await load();
      error = null;
      toast.info(`Deleted “${track.title}” from “${name}”`);
    } catch (e) {
      report('could not delete the track', e);
    } finally {
      editBusy = false;
    }
  }

  async function moveCustomTrack(index: number, to: number) {
    const id = editingId;
    if (id === null || editBusy) return;
    if (to < 0 || to >= editingTracks.length || to === index) return;
    editBusy = true;
    try {
      const tracks = await ipc.playlistMoveTrack(id, index, to);
      if (editingId === id) editingTracks = tracks;
      await load();
      error = null;
    } catch (e) {
      report('could not move the track', e);
    } finally {
      editBusy = false;
    }
  }

  async function sortCustom() {
    const id = editingId;
    if (id === null || editBusy || editingTracks.length < 2) return;
    editBusy = true;
    const name = editingSummary?.name ?? 'playlist';
    try {
      const tracks = await ipc.playlistSortTracks(id, sortKey, sortDesc);
      if (editingId === id) editingTracks = tracks;
      await load();
      error = null;
      const field = sortOptions.find((option) => option.value === sortKey)?.label ?? sortKey;
      toast.success(
        `Sorted “${name}” by ${field.toLowerCase()} (${sortDesc ? 'descending' : 'ascending'})`
      );
    } catch (e) {
      report('could not sort the playlist', e);
    } finally {
      editBusy = false;
    }
  }

  async function playCustom(index?: number) {
    const id = editingId;
    if (id === null || editingTracks.length === 0) return;
    try {
      playlist.apply(await ipc.playlistPlay(id, index));
      error = null;
      const label =
        index === undefined
          ? editingSummary?.name ?? 'playlist'
          : editingTracks[index]?.title ?? editingSummary?.name ?? 'playlist';
      toast.info(`Playing “${label}”`);
    } catch (e) {
      report('could not play the playlist', e);
    }
  }
</script>

{#snippet playlistBlock(summary: PlaylistSummary, grid: boolean)}
  <div class="block" class:grid-card={grid} class:open={selected === summary.id} role="listitem">
    <div class="row">
      <button
        class="opener"
        onclick={() => open(summary.id)}
        aria-expanded={selected === summary.id}
        title={summary.name}
      >
        <PlaylistMosaic artworks={artworks[summary.id] ?? []} variant={grid ? 'grid' : 'list'} />
        <span class="main">
          <span class="title truncate">{summary.name}</span>
          <span class="meta truncate">
            {summary.track_count}
            {summary.track_count === 1 ? 'track' : 'tracks'}
            {#if summary.total_duration > 0}· {formatTime(summary.total_duration)}{/if}
            {#if date(summary.updated_at)}· changed {date(summary.updated_at)}{/if}
          </span>
        </span>
        <span class="chev" aria-hidden="true">
          <Icon name="chevronDown" size={14} />
        </span>
      </button>
      <div class="row-actions">
        <button
          class="act small"
          disabled={summary.track_count === 0}
          onclick={() => play(summary.id)}
          title="Play this playlist as the queue"
        >
          Play
        </button>
        {#if pickers}
          <button
            class="act small"
            disabled={summary.track_count === 0}
            onclick={() => exportPlaylist(summary)}
            title="Write as .m3u (a .pls name writes pls)"
          >
            Export…
          </button>
        {/if}
        <button
          class="act small danger"
          onclick={() => askDelete(summary)}
          aria-label={`Delete playlist “${summary.name}”`}
          title="Delete playlist"
        >
          Delete
        </button>
      </div>
    </div>

    {#if selected === summary.id}
      <div class="tracks" role="list" aria-label={`Tracks in ${summary.name}`}>
        {#each selectedTracks as track, i (track.path + '#' + i)}
          {@const current = playlist.source === summary.name && playlist.index === i}
          <button
            class="track"
            class:current
            class:picked={pickedRow?.id === summary.id && pickedRow.index === i}
            aria-current={current ? 'true' : undefined}
            onclick={() => (pickedRow = { id: summary.id, index: i })}
            ondblclick={() => play(summary.id, i)}
            oncontextmenu={(event) => openRowMenu(event, summary.id, i)}
            onkeydown={(event) => onRowKeyDown(event, summary.id, i)}
            title={track.path}
          >
            <span class="num">
              {#if current}
                <Icon name={player.isPlaying ? 'pause' : 'play'} size={13} />
              {:else}
                {i + 1}
              {/if}
            </span>
            <span class="main">
              <span class="title truncate">{track.title}</span>
              {#if track.subtitle}
                <span class="artist truncate">{track.subtitle}</span>
              {/if}
            </span>
            <span class="time">{track.duration > 0 ? formatTime(track.duration) : ''}</span>
          </button>
        {/each}
        {#if selectedTracks.length === 0}
          <p class="hint pad">This playlist has no tracks.</p>
        {/if}
      </div>
    {/if}
  </div>
{/snippet}

<div class="screen">
  <header class="head">
    <h1>Playlists</h1>
    <p>
      {#if activeTab === 'saved'}
        {lists.length}
        {lists.length === 1 ? 'playlist' : 'playlists'}
        {#if playlist.items.length > 0}
          · {playlist.items.length} in the queue
        {/if}
      {:else if editingSummary}
        Editing “{editingSummary.name}” · {editingTracks.length}
        {editingTracks.length === 1 ? 'track' : 'tracks'}
      {:else}
        Build and arrange a playlist by hand — add songs, delete them, reorder, or sort.
      {/if}
    </p>
  </header>

  <div class="tabs" role="tablist" aria-label="Playlist views">
    <button
      bind:this={savedTab}
      class="tab"
      class:on={activeTab === 'saved'}
      role="tab"
      id="saved-playlists-tab"
      aria-selected={activeTab === 'saved'}
      aria-controls="saved-playlists-panel"
      tabindex={activeTab === 'saved' ? 0 : -1}
      onclick={() => selectTab('saved')}
      onkeydown={onTabKeyDown}
    >
      Saved
      <span class="count">{lists.length}</span>
    </button>
    <button
      bind:this={customTab}
      class="tab"
      class:on={activeTab === 'custom'}
      role="tab"
      id="custom-playlist-tab"
      aria-selected={activeTab === 'custom'}
      aria-controls="custom-playlist-panel"
      tabindex={activeTab === 'custom' ? 0 : -1}
      onclick={() => selectTab('custom')}
      onkeydown={onTabKeyDown}
    >
      Custom playlist
    </button>
  </div>

  {#if error}
    <p class="error" role="alert">{error}</p>
  {/if}

  {#if activeTab === 'saved'}
    <div class="panel" id="saved-playlists-panel" role="tabpanel" aria-labelledby="saved-playlists-tab">
      <div class="toolbar">
        <input
          class="name"
          type="text"
          bind:value={createName}
          placeholder="Name for the current queue"
          spellcheck="false"
          aria-label="New playlist name"
          onkeydown={(e) => {
            if (e.key === 'Enter') void createFromQueue();
          }}
        />
        <button
          class="act"
          disabled={createName.trim() === '' || playlist.items.length === 0}
          onclick={createFromQueue}
          title={playlist.items.length === 0 ? 'Play something first — the queue is what gets saved' : ''}
        >
          Save playlist
        </button>
        {#if pickers}
          <button class="act" onclick={importFile} title="Import an .m3u or .pls file">
            Import…
          </button>
        {/if}
        <div class="spacer"></div>
        <div class="view-toggle" role="group" aria-label="Saved playlists view">
          <button
            class="view-btn"
            class:on={layout === 'list'}
            aria-pressed={layout === 'list'}
            onclick={() => (layout = 'list')}
            title="List view"
          >
            <Icon name="list" size={15} />
            <span>List</span>
          </button>
          <button
            class="view-btn"
            class:on={layout === 'grid'}
            aria-pressed={layout === 'grid'}
            onclick={() => (layout = 'grid')}
            title="Grid view"
          >
            <Icon name="grid" size={15} />
            <span>Grid</span>
          </button>
        </div>
      </div>

      {#if lists.length === 0}
        <div class="empty">
          <Icon name="playlist" size={36} weight={1.4} />
          <p>{loaded ? 'No playlists yet.' : 'Loading…'}</p>
          {#if loaded}
            <p class="hint">Play a list, then save the queue under a name above.</p>
          {/if}
        </div>
      {:else if layout === 'list'}
        <div class="list" role="list" aria-label="Saved playlists">
          {#each lists as summary (summary.id)}
            {@render playlistBlock(summary, false)}
          {/each}
        </div>
      {:else}
        <div class="cards" role="list" aria-label="Saved playlists">
          {#each lists as summary (summary.id)}
            {@render playlistBlock(summary, true)}
          {/each}
        </div>
      {/if}
    </div>
  {:else}
    <div class="panel" id="custom-playlist-panel" role="tabpanel" aria-labelledby="custom-playlist-tab">
      <div class="toolbar">
        <label class="pick">
          <span class="pick-label">Playlist</span>
          <span class="select-wrap">
            <select
              class="custom-select"
              value={editingId === null ? '' : String(editingId)}
              onchange={(e) => {
                const value = e.currentTarget.value;
                void selectCustom(value === '' ? null : Number(value));
              }}
              disabled={lists.length === 0 || editBusy}
              aria-label="Playlist to edit"
            >
              {#if lists.length === 0}
                <option value="">{loaded ? 'No playlists yet' : 'Loading…'}</option>
              {/if}
              {#each lists as list (list.id)}
                <option value={String(list.id)}>{list.name} ({list.track_count})</option>
              {/each}
            </select>
            <span class="chev" aria-hidden="true"><Icon name="chevronDown" size={13} /></span>
          </span>
        </label>
        <div class="spacer"></div>
        <form
          class="new-list"
          onsubmit={(e) => {
            e.preventDefault();
            void createCustom();
          }}
        >
          <input
            class="name"
            type="text"
            bind:value={customName}
            placeholder="Name for a new custom playlist"
            spellcheck="false"
            aria-label="New custom playlist name"
            disabled={editBusy}
          />
          <button
            class="act"
            type="submit"
            disabled={customName.trim() === '' || editBusy}
          >
            Create playlist
          </button>
        </form>
      </div>

      {#if editingId === null}
        <div class="empty">
          <Icon name="playlist" size={36} weight={1.4} />
          <p>{loaded ? 'Choose a playlist above or create a custom one.' : 'Loading…'}</p>
          {#if loaded}
            <p class="hint">
              Custom playlists can be filled from your library, the queue, or any track's 3-dot
              menu.
            </p>
          {/if}
        </div>
      {:else if editingLoading}
        <div class="empty">
          <p>Loading songs…</p>
        </div>
      {:else}
        {@const summary = editingSummary}
        <div class="editor">
          <div class="editor-head">
            <div class="editor-title">
              <h2 class="truncate">{summary?.name ?? 'Playlist'}</h2>
              <p class="note">
                {editingTracks.length}
                {editingTracks.length === 1 ? 'track' : 'tracks'}
                {#if editingDuration > 0}
                  · {formatTime(editingDuration)}
                {/if}
              </p>
            </div>
            <div class="spacer"></div>
            {#if summary}
              <button
                class="act"
                disabled={editingTracks.length === 0 || editBusy}
                onclick={() => playCustom()}
                title="Play this playlist as the queue"
              >
                Play
              </button>
              <button
                class="act danger"
                disabled={editBusy}
                onclick={() => askDelete(summary)}
                title="Delete playlist"
              >
                Delete playlist
              </button>
            {/if}
          </div>

          <div class="toolbar">
            <span class="note">Sort</span>
            <select
              class="custom-select small"
              value={sortKey}
              onchange={(e) => (sortKey = e.currentTarget.value as PlaylistSortKey)}
              aria-label="Sort songs by"
              disabled={editingTracks.length < 2 || editBusy}
            >
              {#each sortOptions as option (option.value)}
                <option value={option.value}>{option.label}</option>
              {/each}
            </select>
            <button
              class="act small"
              disabled={editingTracks.length < 2 || editBusy}
              onclick={() => (sortDesc = !sortDesc)}
              aria-pressed={sortDesc}
              title="Toggle sort direction"
            >
              {sortDesc ? 'Descending' : 'Ascending'}
            </button>
            <button
              class="act small"
              disabled={editingTracks.length < 2 || editBusy}
              onclick={sortCustom}
              title="Sort the saved order"
            >
              Sort
            </button>
            <div class="spacer"></div>
            <button
              class="act small"
              disabled={playlist.items.length === 0 || editBusy}
              onclick={addQueueToCustom}
              title={playlist.items.length === 0
                ? 'Play something first — the queue is what gets added'
                : 'Append every current queue track'}
            >
              Add queue ({playlist.items.length})
            </button>
          </div>

          <div class="search-row">
            <span class="search-box">
              <Icon name="search" size={15} />
              <input
                type="text"
                bind:value={searchQuery}
                placeholder="Search the library to add songs"
                aria-label="Search the library to add songs"
                spellcheck="false"
              />
              {#if searchQuery !== ''}
                <button
                  class="clear-search"
                  onclick={() => (searchQuery = '')}
                  aria-label="Clear song search"
                  title="Clear search"
                >
                  <Icon name="close" size={13} />
                </button>
              {/if}
            </span>
            <span class="note">
              {#if searching}
                Searching…
              {:else if searchQuery.trim() !== ''}
                Add a song from the results below.
              {/if}
            </span>
          </div>

          {#if searchQuery.trim() !== ''}
            <div class="search-results" aria-label="Library search results">
              {#if searching && searchResults.length === 0}
                <p class="hint pad">Searching the library…</p>
              {:else if searchResults.length === 0}
                <p class="hint pad">No songs match “{searchQuery.trim()}”.</p>
              {:else}
                {#each searchResults as track (track.id)}
                  <div class="result">
                    <span class="main">
                      <span class="title truncate">{track.title}</span>
                      <span class="artist truncate">
                        {track.artist || 'Unknown artist'}{#if track.album} · {track.album}{/if}
                      </span>
                    </span>
                    <span class="time">{track.duration > 0 ? formatTime(track.duration) : ''}</span>
                    <button
                      class="act small"
                      disabled={editBusy}
                      onclick={() => addSearchTrack(track)}
                      aria-label={`Add “${track.title}” to the playlist`}
                    >
                      Add
                    </button>
                  </div>
                {/each}
              {/if}
            </div>
          {/if}

          <div
            class="tracks editable"
            role="list"
            aria-label={`Songs in ${summary?.name ?? 'playlist'}`}
          >
            {#each editingTracks as track, i (track.path + '#' + i)}
              {@const current = summary !== null && playlist.source === summary.name && playlist.index === i}
              <div class="edit-row" class:current role="listitem">
                <button
                  class="play"
                  onclick={() => playCustom(i)}
                  title={track.path}
                  aria-label={`Play “${track.title}”`}
                >
                  <span class="num">
                    {#if current}
                      <Icon name={player.isPlaying ? 'pause' : 'play'} size={13} />
                    {:else}
                      {i + 1}
                    {/if}
                  </span>
                  <span class="main">
                    <span class="title truncate">{track.title}</span>
                    {#if track.subtitle}
                      <span class="artist truncate">{track.subtitle}</span>
                    {/if}
                  </span>
                  <span class="time">{track.duration > 0 ? formatTime(track.duration) : ''}</span>
                </button>
                <button
                  class="iconbtn up"
                  disabled={i === 0 || editBusy}
                  onclick={() => moveCustomTrack(i, i - 1)}
                  aria-label={`Move “${track.title}” up`}
                  title="Move up"
                >
                  <Icon name="chevronDown" size={14} />
                </button>
                <button
                  class="iconbtn"
                  disabled={i === editingTracks.length - 1 || editBusy}
                  onclick={() => moveCustomTrack(i, i + 1)}
                  aria-label={`Move “${track.title}” down`}
                  title="Move down"
                >
                  <Icon name="chevronDown" size={14} />
                </button>
                <button
                  class="iconbtn danger"
                  disabled={editBusy}
                  onclick={() => removeCustomTrack(i, track)}
                  aria-label={`Delete “${track.title}” from the playlist`}
                  title="Delete from playlist"
                >
                  <Icon name="close" size={14} />
                </button>
              </div>
            {/each}
            {#if editingTracks.length === 0}
              <p class="hint pad">
                No songs yet. Search the library above, add the queue, or use a track's 3-dot menu
                to add it here.
              </p>
            {/if}
          </div>
        </div>
      {/if}
    </div>
  {/if}
</div>

{#if pendingDelete}
  <ConfirmDialog
    title="Delete playlist?"
    message={pendingDelete.summary.track_count === 0
      ? `Delete the empty playlist “${pendingDelete.summary.name}”? This cannot be undone. Audio files stay on disk.`
      : `Delete “${pendingDelete.summary.name}” and its ${pendingDelete.summary.track_count} ${pendingDelete.summary.track_count === 1 ? 'track' : 'tracks'}? This cannot be undone. Audio files stay on disk.`}
    confirmLabel="Delete playlist"
    busy={pendingDelete.busy}
    error={pendingDelete.error}
    onConfirm={confirmDelete}
    onCancel={() => (pendingDelete = null)}
  />
{/if}

{#if rowMenu !== null && menuRow !== null}
  <ContextMenu
    x={rowMenu.x}
    y={rowMenu.y}
    items={rowActions}
    heading={menuRow.title}
    label="Track actions"
    onChoose={chooseRowAction}
    onClose={() => (rowMenu = null)}
  />
{/if}

{#if rowAdding !== null}
  <AddToPlaylistMenu
    anchor={rowAdding.anchor}
    item={rowAdding.item}
    onClose={() => (rowAdding = null)}
    onAdded={() => (rowAdding = null)}
  />
{/if}

{#if rowInfo !== null}
  <TrackInfoDialog
    path={rowInfo}
    onClose={() => (rowInfo = null)}
    onSaved={(saved) => {
      library.refreshTrack(saved.path);
      playlist.retitle(saved.path, saved.title, saved.artist, saved.artwork_id);
      // The playlist keeps its own copy of the display fields, so the open
      // list is re-read rather than patched here.
      if (selected !== null) void open(selected);
    }}
    getPosition={() => player.displayPosition}
    onArtworkApplied={() => {
      if (rowInfo !== null) library.refreshTrack(rowInfo);
    }}
  />
{/if}

<style>
  .screen {
    height: 100%;
    display: flex;
    flex-direction: column;
    min-height: 0;
    padding: 22px 24px 0;
    gap: 12px;
  }

  .head {
    flex: none;
  }

  h1 {
    font-family: var(--font-display);
    font-size: 22px;
  }

  .head p {
    margin: 2px 0 0;
    font-size: 12.5px;
    color: var(--text-muted);
  }

  .tabs {
    flex: none;
    display: inline-flex;
    align-self: flex-start;
    padding: 2px;
    gap: 2px;
    border: 1px solid var(--border);
    border-radius: var(--r-sm);
    background: var(--bg-base);
  }

  .tab {
    display: inline-flex;
    align-items: center;
    gap: 7px;
    padding: 0 12px;
    height: calc(var(--ctl-size) - 8px);
    border-radius: calc(var(--r-sm) - 2px);
    font-size: 12.5px;
    font-weight: 500;
    white-space: nowrap;
    color: var(--text-muted);
    transition:
      background var(--t-fast) var(--ease-out),
      color var(--t-fast) var(--ease-out);
  }

  .tab:hover:not(.on) {
    background: var(--bg-hover);
    color: var(--text);
  }

  .tab.on {
    background: var(--bg-selected);
    color: var(--accent);
  }

  .count {
    font-size: 11px;
    font-variant-numeric: tabular-nums;
    color: var(--text-faint);
  }

  .tab.on .count {
    color: inherit;
    opacity: 0.85;
  }

  .panel {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    gap: 12px;
  }

  .error {
    flex: none;
    margin: 0;
    padding: 9px 12px;
    border-radius: var(--r-sm);
    background: color-mix(in oklab, var(--danger) 14%, transparent);
    color: var(--danger);
    font-size: 12.5px;
  }

  .toolbar {
    flex: none;
    display: flex;
    align-items: center;
    gap: 10px;
    flex-wrap: wrap;
  }

  .spacer {
    flex: 1;
  }

  .name {
    flex: 1 1 200px;
    max-width: 320px;
    height: calc(var(--ctl-size) + 6px);
    padding-inline: 12px;
    border: 1px solid var(--border);
    border-radius: var(--r-md);
    background: var(--bg-surface);
    color: var(--text);
    font-size: 12.5px;
  }

  .name:focus {
    border-color: var(--accent);
    outline: none;
  }

  .act {
    height: calc(var(--ctl-size) + 6px);
    padding-inline: 12px;
    border: 1px solid var(--border);
    border-radius: var(--r-md);
    background: var(--bg-surface);
    color: var(--text);
    font-size: 12.5px;
    transition:
      background var(--t-fast) var(--ease-out),
      opacity var(--t-fast) var(--ease-out),
      color var(--t-fast) var(--ease-out);
  }

  .act.small {
    height: calc(var(--ctl-size) + 2px);
    padding-inline: 10px;
    font-size: 12px;
  }

  .act:hover:not(:disabled) {
    background: var(--bg-hover);
  }

  .act:disabled {
    opacity: 0.45;
  }

  .act.danger:hover:not(:disabled) {
    color: var(--danger);
  }

  .view-toggle {
    flex: none;
    display: inline-flex;
    align-items: center;
    height: calc(var(--ctl-size) + 6px);
    padding: 2px;
    gap: 2px;
    border: 1px solid var(--border);
    border-radius: var(--r-md);
    background: var(--bg-base);
  }

  .view-btn {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    height: 100%;
    padding: 0 10px;
    border-radius: calc(var(--r-md) - 2px);
    font-size: 12px;
    font-weight: 500;
    color: var(--text-muted);
    transition:
      background var(--t-fast) var(--ease-out),
      color var(--t-fast) var(--ease-out);
  }

  .view-btn:hover:not(.on) {
    background: var(--bg-hover);
    color: var(--text);
  }

  .view-btn.on {
    background: var(--bg-selected);
    color: var(--accent);
  }

  .note {
    font-size: 12px;
    color: var(--text-faint);
  }

  .empty {
    flex: 1;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 10px;
    color: var(--text-faint);
  }

  .empty p {
    margin: 0;
    font-size: 13px;
  }

  .hint {
    font-size: 12px;
    color: var(--text-faint);
  }

  .hint.pad {
    padding: 8px 12px;
    margin: 0;
  }

  .list {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    display: flex;
    flex-direction: column;
    gap: 6px;
    padding-bottom: 16px;
  }

  .cards {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(190px, 1fr));
    align-items: start;
    gap: 12px;
    padding-bottom: 16px;
  }

  .block {
    border: 1px solid var(--border);
    border-radius: var(--r-md);
    background: var(--bg-surface);
  }

  .block.open {
    border-color: var(--accent);
  }

  .row {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 8px 10px;
  }

  .row-actions {
    flex: none;
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .opener {
    flex: 1;
    min-width: 0;
    display: flex;
    align-items: center;
    gap: 10px;
    text-align: left;
    color: var(--text-muted);
  }

  .opener:hover {
    color: var(--text);
  }

  .chev {
    flex: none;
    display: grid;
    place-items: center;
    color: var(--text-faint);
  }

  .block.open .chev :global(svg) {
    transform: rotate(180deg);
  }

  .grid-card .row {
    flex-direction: column;
    align-items: stretch;
    gap: 8px;
    padding: 10px;
  }

  .grid-card .opener {
    position: relative;
    flex: none;
    flex-direction: column;
    align-items: stretch;
    gap: 8px;
    width: 100%;
  }

  .grid-card .chev {
    position: absolute;
    top: 7px;
    right: 7px;
    width: 22px;
    height: 22px;
    border: 1px solid var(--border);
    border-radius: var(--r-sm);
    background: var(--bg-surface);
  }

  .grid-card .row-actions .act {
    flex: 1;
    min-width: 0;
    padding-inline: 6px;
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
    color: var(--text);
  }

  .meta {
    font-size: 11.5px;
    color: var(--text-faint);
  }

  .tracks {
    border-top: 1px solid var(--border);
    padding: 6px;
    display: flex;
    flex-direction: column;
    gap: 2px;
    max-height: 320px;
    overflow-y: auto;
  }

  .track {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 6px 8px;
    border-radius: var(--r-sm);
    text-align: left;
    color: var(--text-muted);
    transition:
      background var(--t-fast) var(--ease-out),
      color var(--t-fast) var(--ease-out);
  }

  .track:hover {
    background: var(--bg-hover);
    color: var(--text);
  }

  /* Selection says where the keyboard and the menu point; the playing row is
     marked separately, and the two are often different rows. */
  .track.picked {
    background: var(--bg-hover);
    color: var(--text);
    box-shadow: inset 0 0 0 1px var(--border-strong);
  }

  .track.current {
    background: var(--bg-selected);
    color: var(--accent);
  }

  .track .title {
    color: inherit;
    font-weight: 500;
  }

  .num {
    flex: none;
    width: 34px;
    text-align: right;
    font-size: 11.5px;
    font-variant-numeric: tabular-nums;
    color: var(--text-faint);
  }

  .track.current .num,
  .edit-row.current .num {
    color: inherit;
  }

  .artist {
    font-size: 11.5px;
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

  .truncate {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  /* --- custom playlist editor ------------------------------------------- */

  .pick {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
  }

  .pick-label {
    font-size: 12px;
    color: var(--text-faint);
  }

  .select-wrap {
    position: relative;
    display: inline-flex;
    align-items: center;
    min-width: 0;
  }

  .custom-select {
    appearance: none;
    height: calc(var(--ctl-size) + 6px);
    max-width: 320px;
    padding: 0 30px 0 12px;
    border: 1px solid var(--border);
    border-radius: var(--r-md);
    background: var(--bg-surface);
    color: var(--text);
    font-size: 12.5px;
    text-overflow: ellipsis;
    cursor: pointer;
    transition: background var(--t-fast) var(--ease-out);
  }

  .custom-select.small {
    height: calc(var(--ctl-size) + 2px);
    max-width: 160px;
    padding: 0 28px 0 10px;
    font-size: 12px;
  }

  .custom-select:hover:not(:disabled) {
    background: var(--bg-hover);
  }

  .custom-select:focus {
    border-color: var(--accent);
    outline: none;
  }

  .custom-select:disabled {
    opacity: 0.45;
    cursor: default;
  }

  .chev {
    position: absolute;
    right: 9px;
    display: grid;
    place-items: center;
    color: var(--text-faint);
    pointer-events: none;
  }

  .new-list {
    display: flex;
    align-items: center;
    gap: 8px;
    flex: 1 1 280px;
    justify-content: flex-end;
    min-width: 0;
  }

  .new-list .name {
    flex: 1 1 160px;
    max-width: 260px;
    min-width: 0;
  }

  .editor {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    gap: 10px;
  }

  .editor-head {
    flex: none;
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
  }

  .editor-title {
    min-width: 0;
  }

  .editor-title h2 {
    margin: 0;
    font-family: var(--font-display);
    font-size: 16px;
    font-weight: 600;
    color: var(--text);
  }

  .editor-title p {
    margin: 2px 0 0;
  }

  .search-row {
    flex: none;
    display: flex;
    align-items: center;
    gap: 10px;
    flex-wrap: wrap;
  }

  .search-box {
    flex: 1 1 240px;
    max-width: 520px;
    display: flex;
    align-items: center;
    gap: 8px;
    height: calc(var(--ctl-size) + 6px);
    padding-inline: 11px;
    border: 1px solid var(--border);
    border-radius: var(--r-md);
    background: var(--bg-surface);
    color: var(--text-faint);
    transition: border-color var(--t-fast) var(--ease-out);
  }

  .search-box:focus-within {
    border-color: var(--accent);
    color: var(--text-muted);
  }

  .search-box input {
    flex: 1;
    min-width: 0;
    height: 100%;
    border: 0;
    background: none;
    color: var(--text);
    font-size: 12.5px;
    outline: none;
  }

  .search-box input::placeholder {
    color: var(--text-faint);
  }

  .clear-search {
    flex: none;
    display: grid;
    place-items: center;
    width: 22px;
    height: 22px;
    border-radius: var(--r-xs);
    color: var(--text-faint);
  }

  .clear-search:hover {
    background: var(--bg-hover);
    color: var(--text);
  }

  .search-results {
    flex: none;
    display: flex;
    flex-direction: column;
    gap: 2px;
    max-height: 220px;
    overflow-y: auto;
    padding: 6px;
    border: 1px solid var(--border);
    border-radius: var(--r-md);
    background: var(--bg-surface);
  }

  .result {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 4px 8px;
    border-radius: var(--r-sm);
    color: var(--text-muted);
    transition: background var(--t-fast) var(--ease-out);
  }

  .result:hover {
    background: var(--bg-hover);
  }

  .result .title {
    color: var(--text);
    font-weight: 500;
  }

  .tracks.editable {
    flex: 1;
    min-height: 120px;
    max-height: none;
    border: 1px solid var(--border);
    border-radius: var(--r-md);
    background: var(--bg-surface);
  }

  .edit-row {
    display: flex;
    align-items: center;
    gap: 4px;
    padding: 2px 4px;
    border-radius: var(--r-sm);
    color: var(--text-muted);
    transition:
      background var(--t-fast) var(--ease-out),
      color var(--t-fast) var(--ease-out);
  }

  .edit-row:hover {
    background: var(--bg-hover);
    color: var(--text);
  }

  .edit-row.current {
    background: var(--bg-selected);
    color: var(--accent);
  }

  .play {
    flex: 1;
    min-width: 0;
    height: calc(var(--ctl-size) + 10px);
    display: flex;
    align-items: center;
    gap: 10px;
    text-align: left;
    color: inherit;
  }

  .edit-row .title {
    color: inherit;
    font-weight: 500;
  }

  .iconbtn {
    flex: none;
    display: grid;
    place-items: center;
    width: 26px;
    height: 26px;
    border-radius: var(--r-xs);
    color: var(--text-muted);
    opacity: 0.72;
    transition:
      opacity var(--t-fast) var(--ease-out),
      background var(--t-fast) var(--ease-out),
      color var(--t-fast) var(--ease-out);
  }

  .edit-row:hover .iconbtn,
  .edit-row:focus-within .iconbtn,
  .edit-row.current .iconbtn {
    opacity: 1;
  }

  .iconbtn:hover:not(:disabled) {
    background: var(--bg-hover);
    color: var(--text);
  }

  .iconbtn:disabled {
    opacity: 0.25;
  }

  .iconbtn.danger:hover:not(:disabled) {
    color: var(--danger);
  }

  .iconbtn.up :global(svg) {
    transform: rotate(180deg);
  }
</style>
