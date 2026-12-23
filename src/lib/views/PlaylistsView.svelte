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

  import { formatDate, t, tn } from '../i18n/index.svelte';
  import Icon from '../icons/Icon.svelte';
  import PlaylistMosaic from './PlaylistMosaic.svelte';
  import ConfirmDialog from '../ConfirmDialog.svelte';
  import ContextMenu, { type ContextAction } from '../ContextMenu.svelte';
  import AddToPlaylistMenu from '../AddToPlaylistMenu.svelte';
  import TrackInfoDialog from '../player/TrackInfoDialog.svelte';
  import {
    ipc,
    IpcUnavailableError,
    type LayoutId,
    type LibraryTrack,
    type PlaylistSortKey,
    type PlaylistSummary,
    type QueueItem
  } from '../ipc';
  import { listKeys } from '../list-keys';
  import ViewToggle from '../ViewToggle.svelte';
  import { library } from '../stores/library.svelte';
  import { input } from '../stores/input.svelte';
  import { playlist, itemOfTrack } from '../stores/playlist.svelte';
  import { player, formatTime } from '../stores/player.svelte';
  import { toast } from '../stores/toast.svelte';

  type Tab = 'saved' | 'custom';

  // Enough random covers for both mosaics to slide through every one: two
  // full grid pages of nine, which the list mosaic walks as pages of four.
  const COVER_LIMIT = 18;

  const sortOptions: { value: PlaylistSortKey; label: string }[] = $derived([
    { value: 'title', label: t('field.title') },
    { value: 'artist', label: t('field.artist') },
    { value: 'duration', label: t('field.length') }
  ]);

  let activeTab = $state<Tab>('saved');
  let savedTab = $state<HTMLButtonElement | undefined>(undefined);
  let customTab = $state<HTMLButtonElement | undefined>(undefined);

  let lists = $state<PlaylistSummary[]>([]);
  let loaded = $state(false);
  let error = $state<string | null>(null);
  let pickers = $state(true);
  let layout = $state<LayoutId>('grid');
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
          report(t('playlist.searchFailed'), e);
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
      error = t('playlist.listFailed', { reason: e instanceof Error ? e.message : String(e) });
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
      toast.success(t('playlist.savedQueue', { name }));
      await load();
    } catch (e) {
      report(t('playlist.createFailed'), e);
    }
  }

  async function importFile() {
    if (!pickers) return;
    try {
      const path = await ipc.pickFile();
      if (path === null) return;
      const summary = await ipc.playlistImportFile(path);
      error = null;
      toast.success(t('playlist.imported', { name: summary.name }));
      await load();
      await open(summary.id);
    } catch (e) {
      report(t('playlist.importFailed'), e);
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
      report(t('playlist.openFailed'), e);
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
        label: current ? (player.isPlaying ? t('common.pause') : t('common.resume')) : t('common.play'),
        icon: current && player.isPlaying ? 'pause' : 'play',
        hint: current || input.mode === 'touch' ? undefined : t('common.doubleClick')
      },
      { value: 'playlist', label: t('playlist.addMenu'), icon: 'playlist', divider: true },
      { value: 'info', label: t('track.infoMenu'), icon: 'info', divider: true }
    ];
  });

  /** Pause the row that is playing, play any other. */
  function playOrToggle(id: number, index: number) {
    const current = playlist.source === currentName && playlist.index === index;
    if (current && player.isPlaying) player.pause();
    else void play(id, index);
  }

  /** A mouse selects, a finger plays, for the reason in `TrackList.svelte`. */
  function onRowClick(event: MouseEvent, id: number, index: number) {
    if (input.isTap(event)) playOrToggle(id, index);
    else if (!input.isTouch(event)) pickedRow = { id, index };
  }

  function onRowDoubleClick(event: MouseEvent, id: number, index: number) {
    if (!input.isTouch(event)) void play(id, index);
  }

  function openRowMenu(event: MouseEvent, id: number, index: number) {
    event.preventDefault();
    event.stopPropagation();
    input.menuOpened(event);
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
      playOrToggle(open.id, open.index);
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
      toast.info(t('playlist.playing', { name: label }));
    } catch (e) {
      report(t('playlist.playFailed'), e);
    }
  }

  async function exportPlaylist(summary: PlaylistSummary) {
    if (!pickers) return;
    try {
      const path = await ipc.pickSaveFile(`${summary.name}.m3u`);
      if (path === null) return;
      await ipc.playlistExport(summary.id, path);
      error = null;
      toast.success(t('playlist.exported', { name: summary.name, file: path }));
    } catch (e) {
      report(t('playlist.exportFailed'), e);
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
      toast.success(t('playlist.deleted', { name: pending.summary.name }));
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
        error: t('playlist.deleteFailed', { reason: e instanceof Error ? e.message : String(e) })
      };
    }
  }

  function date(seconds: number): string {
    return seconds > 0
      ? formatDate(seconds, {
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
      if (token === editLoadToken) report(t('playlist.openFailed'), e);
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
      toast.success(t('playlist.createdCustom', { name }));
      await load();
      activeTab = 'custom';
      await selectCustom(id);
    } catch (e) {
      report(t('playlist.createFailed'), e);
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
      toast.success(tn('playlist.addedFromQueue', count));
    } catch (e) {
      report(t('playlist.addQueueFailed'), e);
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
      toast.success(t('playlist.addedOne', { title: track.title }));
    } catch (e) {
      report(t('playlist.addOneFailed'), e);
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
      toast.info(t('playlist.trackDeleted', { title: track.title, playlist: name }));
    } catch (e) {
      report(t('playlist.trackDeleteFailed'), e);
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
      report(t('playlist.moveFailed'), e);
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
        t(sortDesc ? 'playlist.sortedDesc' : 'playlist.sortedAsc', {
          name,
          field: field.toLocaleLowerCase()
        })
      );
    } catch (e) {
      report(t('playlist.sortFailed'), e);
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
      toast.info(t('playlist.playing', { name: label }));
    } catch (e) {
      report(t('playlist.playFailed'), e);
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
            {tn('count.tracks', summary.track_count)}
            {#if summary.total_duration > 0}· {formatTime(summary.total_duration)}{/if}
            {#if date(summary.updated_at)}{t('playlist.changed', { date: date(summary.updated_at) })}{/if}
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
          title={t('playlist.playHint')}
        >
          {t('common.play')}
        </button>
        {#if pickers}
          <button
            class="act small"
            disabled={summary.track_count === 0}
            onclick={() => exportPlaylist(summary)}
            title={t('playlist.exportHint')}
          >
            {t('common.export')}
          </button>
        {/if}
        <button
          class="act small danger"
          onclick={() => askDelete(summary)}
          aria-label={t('playlist.deleteNamed', { name: summary.name })}
          title={t('playlist.delete')}
        >
          {t('common.delete')}
        </button>
      </div>
    </div>

    {#if selected === summary.id}
      <div
        class="tracks"
        role="list"
        aria-label={t('playlist.tracksIn', { name: summary.name })}
        {@attach listKeys({ count: () => selectedTracks.length })}
      >
        {#each selectedTracks as track, i (track.path + '#' + i)}
          {@const current = playlist.source === summary.name && playlist.index === i}
          <div class="line" role="listitem" data-index={i}>
            <button
              class="track"
              class:current
              class:picked={pickedRow?.id === summary.id && pickedRow.index === i}
              aria-current={current ? 'true' : undefined}
              onclick={(event) => onRowClick(event, summary.id, i)}
              ondblclick={(event) => onRowDoubleClick(event, summary.id, i)}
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
            {#if input.mode === 'touch'}
              <button
                class="iconbtn"
                onclick={(event) => openRowMenu(event, summary.id, i)}
                aria-label={t('track.actions')}
                aria-haspopup="menu"
              >
                <Icon name="more" size={18} />
              </button>
            {/if}
          </div>
        {/each}
        {#if selectedTracks.length === 0}
          <p class="hint pad">{t('playlist.noTracks')}</p>
        {/if}
      </div>
    {/if}
  </div>
{/snippet}

<div class="screen">
  <header class="head">
    <h1>{t('nav.playlists')}</h1>
    <p>
      {#if activeTab === 'saved'}
        {tn('count.playlists', lists.length)}
        {#if playlist.items.length > 0}
          {t('playlist.inQueue', { count: playlist.items.length })}
        {/if}
      {:else if editingSummary}
        {tn('playlist.editing', editingTracks.length, { name: editingSummary.name })}
      {:else}
        {t('playlist.customIntro')}
      {/if}
    </p>
  </header>

  <div class="tabs" role="tablist" aria-label={t('playlist.views')}>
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
      {t('common.saved')}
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
      {t('playlist.custom')}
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
          placeholder={t('playlist.queueName')}
          spellcheck="false"
          aria-label={t('playlist.newName')}
          onkeydown={(e) => {
            if (e.key === 'Enter') void createFromQueue();
          }}
        />
        <button
          class="act"
          disabled={createName.trim() === '' || playlist.items.length === 0}
          onclick={createFromQueue}
          title={playlist.items.length === 0 ? t('playlist.needQueueSave') : ''}
        >
          {t('playlist.save')}
        </button>
        {#if pickers}
          <button class="act" onclick={importFile} title={t('playlist.importHint')}>
            {t('common.import')}
          </button>
        {/if}
        <div class="spacer"></div>
        <ViewToggle
          value={layout}
          label={t('playlist.savedView')}
          onChange={(value) => (layout = value)}
        />
      </div>

      {#if lists.length === 0}
        <div class="empty">
          <Icon name="playlist" size={36} weight={1.4} />
          <p>{loaded ? t('playlist.noneSentence') : t('common.loading')}</p>
          {#if loaded}
            <p class="hint">{t('playlist.noneHint')}</p>
          {/if}
        </div>
      {:else if layout === 'list'}
        <div class="list" role="list" aria-label={t('playlist.savedList')}>
          {#each lists as summary (summary.id)}
            {@render playlistBlock(summary, false)}
          {/each}
        </div>
      {:else}
        <div class="cards" role="list" aria-label={t('playlist.savedList')}>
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
          <span class="pick-label">{t('playlist.one')}</span>
          <span class="select-wrap">
            <select
              class="custom-select"
              value={editingId === null ? '' : String(editingId)}
              onchange={(e) => {
                const value = e.currentTarget.value;
                void selectCustom(value === '' ? null : Number(value));
              }}
              disabled={lists.length === 0 || editBusy}
              aria-label={t('playlist.toEdit')}
            >
              {#if lists.length === 0}
                <option value="">{loaded ? t('playlist.noneYet') : t('common.loading')}</option>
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
            placeholder={t('playlist.customNameHint')}
            spellcheck="false"
            aria-label={t('playlist.customName')}
            disabled={editBusy}
          />
          <button
            class="act"
            type="submit"
            disabled={customName.trim() === '' || editBusy}
          >
            {t('playlist.create')}
          </button>
        </form>
      </div>

      {#if editingId === null}
        <div class="empty">
          <Icon name="playlist" size={36} weight={1.4} />
          <p>{loaded ? t('playlist.chooseFirst') : t('common.loading')}</p>
          {#if loaded}
            <p class="hint">
              {t('playlist.customHelp')}
            </p>
          {/if}
        </div>
      {:else if editingLoading}
        <div class="empty">
          <p>{t('playlist.loadingSongs')}</p>
        </div>
      {:else}
        {@const summary = editingSummary}
        <div class="editor">
          <div class="editor-head">
            <div class="editor-title">
              <h2 class="truncate">{summary?.name ?? t('playlist.one')}</h2>
              <p class="note">
                {tn('count.tracks', editingTracks.length)}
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
                title={t('playlist.playHint')}
              >
                {t('common.play')}
              </button>
              <button
                class="act danger"
                disabled={editBusy}
                onclick={() => askDelete(summary)}
                title={t('playlist.delete')}
              >
                {t('playlist.delete')}
              </button>
            {/if}
          </div>

          <div class="toolbar">
            <span class="note">{t('common.sort')}</span>
            <select
              class="custom-select small"
              value={sortKey}
              onchange={(e) => (sortKey = e.currentTarget.value as PlaylistSortKey)}
              aria-label={t('songs.sortBy')}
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
              title={t('playlist.toggleSort')}
            >
              {sortDesc ? t('songs.descending') : t('songs.ascending')}
            </button>
            <button
              class="act small"
              disabled={editingTracks.length < 2 || editBusy}
              onclick={sortCustom}
              title={t('playlist.sortHint')}
            >
              {t('common.sort')}
            </button>
            <div class="spacer"></div>
            <button
              class="act small"
              disabled={playlist.items.length === 0 || editBusy}
              onclick={addQueueToCustom}
              title={playlist.items.length === 0
                ? t('playlist.needQueueAdd')
                : t('playlist.appendQueue')}
            >
              {t('playlist.addQueue', { count: playlist.items.length })}
            </button>
          </div>

          <div class="search-row">
            <span class="search-box">
              <Icon name="search" size={15} />
              <input
                type="text"
                data-search
                bind:value={searchQuery}
                placeholder={t('playlist.searchToAdd')}
                aria-label={t('playlist.searchToAdd')}
                spellcheck="false"
              />
              {#if searchQuery !== ''}
                <button
                  class="clear-search"
                  onclick={() => (searchQuery = '')}
                  aria-label={t('playlist.clearSongSearch')}
                  title={t('common.clearSearch')}
                >
                  <Icon name="close" size={13} />
                </button>
              {/if}
            </span>
            <span class="note">
              {#if searching}
                {t('common.searching')}
              {:else if searchQuery.trim() !== ''}
                {t('playlist.addFromResults')}
              {/if}
            </span>
          </div>

          {#if searchQuery.trim() !== ''}
            <div class="search-results" aria-label={t('playlist.libraryResults')}>
              {#if searching && searchResults.length === 0}
                <p class="hint pad">{t('playlist.searchingLibrary')}</p>
              {:else if searchResults.length === 0}
                <p class="hint pad">{t('playlist.noSongMatch', { query: searchQuery.trim() })}</p>
              {:else}
                {#each searchResults as track (track.id)}
                  <div class="result">
                    <span class="main">
                      <span class="title truncate">{track.title}</span>
                      <span class="artist truncate">
                        {track.artist || t('common.unknownArtist')}{#if track.album} · {track.album}{/if}
                      </span>
                    </span>
                    <span class="time">{track.duration > 0 ? formatTime(track.duration) : ''}</span>
                    <button
                      class="act small"
                      disabled={editBusy}
                      onclick={() => addSearchTrack(track)}
                      aria-label={t('playlist.addTitle', { title: track.title })}
                    >
                      {t('common.add')}
                    </button>
                  </div>
                {/each}
              {/if}
            </div>
          {/if}

          <div
            class="tracks editable"
            role="list"
            aria-label={t('playlist.songsIn', { name: summary?.name ?? 'playlist' })}
            {@attach listKeys({ count: () => editingTracks.length })}
          >
            {#each editingTracks as track, i (track.path + '#' + i)}
              {@const current = summary !== null && playlist.source === summary.name && playlist.index === i}
              <div class="edit-row" class:current role="listitem" data-index={i}>
                <button
                  class="play"
                  onclick={() => playCustom(i)}
                  title={track.path}
                  aria-label={t('playlist.playTitle', { title: track.title })}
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
                  aria-label={t('common.moveUpItem', { title: track.title })}
                  title={t('common.moveUp')}
                >
                  <Icon name="chevronDown" size={14} />
                </button>
                <button
                  class="iconbtn"
                  disabled={i === editingTracks.length - 1 || editBusy}
                  onclick={() => moveCustomTrack(i, i + 1)}
                  aria-label={t('common.moveDownItem', { title: track.title })}
                  title={t('common.moveDown')}
                >
                  <Icon name="chevronDown" size={14} />
                </button>
                <button
                  class="iconbtn danger"
                  disabled={editBusy}
                  onclick={() => removeCustomTrack(i, track)}
                  aria-label={t('playlist.removeTitle', { title: track.title })}
                  title={t('playlist.removeFrom')}
                >
                  <Icon name="close" size={14} />
                </button>
              </div>
            {/each}
            {#if editingTracks.length === 0}
              <p class="hint pad">
                {t('playlist.noSongsYet')}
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
    title={t('playlist.deleteAsk')}
    message={pendingDelete.summary.track_count === 0
      ? t('playlist.deleteEmptyWarn', { name: pendingDelete.summary.name })
      : tn('playlist.deleteWarn', pendingDelete.summary.track_count, { name: pendingDelete.summary.name })}
    confirmLabel={t('playlist.delete')}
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
    label={t('track.actions')}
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

  .line {
    display: flex;
    align-items: center;
    gap: 4px;
  }

  .track {
    flex: 1;
    min-width: 0;
    min-height: var(--hit-min);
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

  /* A card is narrow, and the ⋮ takes what the title had. */
  :global([data-input='touch']) .grid-card .track .time {
    display: none;
  }

  :global([data-input='touch']) .grid-card .track .num {
    width: 20px;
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
    width: max(26px, var(--hit-min));
    height: max(26px, var(--hit-min));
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
