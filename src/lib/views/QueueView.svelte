<script lang="ts">
  /** The play queue, editable, and the Recently played history.
   *
   *  Two tabs share this screen. **Queue** is the live queue: click
   *  a row to play it, remove or move rows, clear the lot, save what is
   *  queued as a playlist, or write it out as an m3u. Edits go to Rust and
   *  the returned snapshot replaces the mirror, so this view cannot show an
   *  order the queue does not have. Every row also has a 3-dot menu that
   *  appends that one song to a saved playlist (or creates one with it).
   *
   *  **Recently played** is history the Rust state pump writes when a track
   *  actually starts (schema v7). It is never cleared automatically: it
   *  survives queue changes, stops and restarts, the tab shows the last 7
   *  days of it, and only the user's Clear button deletes rows. Each row
   *  plays the recent list as a new queue and has a 3-dot menu that appends
   *  that one song to a saved playlist (or creates one with it).
   *
   *  Removing the playing track stops nothing — the engine keeps playing
   *  the file — but the row loses its highlight, because the queue no
   *  longer claims it. That is stated on the row's remove button rather
   *  than discovered. */

  import { formatDate, t, tn } from '../i18n/index.svelte';
  import Icon from '../icons/Icon.svelte';
  import Artwork from '../Artwork.svelte';
  import VirtualList from '../VirtualList.svelte';
  import TransportModes from '../TransportModes.svelte';
  import AddToPlaylistMenu from '../AddToPlaylistMenu.svelte';
  import ConfirmDialog from '../ConfirmDialog.svelte';
  import { ipc, IpcUnavailableError, type RecentTrack } from '../ipc';
  import { playlist, type PlaylistItem } from '../stores/playlist.svelte';
  import { player, formatTime } from '../stores/player.svelte';
  import { settings } from '../stores/settings.svelte';
  import { input } from '../stores/input.svelte';
  import { toast } from '../stores/toast.svelte';
  import { ui } from '../stores/ui.svelte';
  import { tokenPx } from '../tokens';

  type Tab = 'queue' | 'recent';

  let activeTab = $state<Tab>('queue');
  let queueTab = $state<HTMLButtonElement | undefined>(undefined);
  let recentTab = $state<HTMLButtonElement | undefined>(undefined);
  let saveName = $state('');
  let error = $state<string | null>(null);
  let pickers = $state(true);

  let recent = $state<RecentTrack[]>([]);
  let recentLoaded = $state(false);
  let pendingClear = $state<{
    kind: 'queue' | 'recent';
    busy: boolean;
    error: string | null;
  } | null>(null);
  let menuTrack = $state<PlaylistItem | null>(null);
  let menuAnchor = $state<HTMLElement | null>(null);

  /** Row height from the skin's own row token, like `TrackList`. */
  const baseRow = $derived.by(() => {
    void settings.skin;
    void settings.density;
    void input.mode;
    return tokenPx('--row-h', 36);
  });
  const rowHeight = $derived(baseRow + 14);
  const artSize = $derived(Math.min(38, rowHeight - 8));

  const totalDuration = $derived(playlist.items.reduce((sum, item) => sum + item.duration, 0));

  $effect(() => {
    playlist.refresh();
    ipc
      .filePickerAvailable()
      .then((ok) => (pickers = ok))
      .catch(() => (pickers = false));
  });

  // Load the history on mount so the tab's count is already known before it
  // is opened, then reload when the tab is selected and whenever the engine
  // changes track or transport state. The pump records the row before it
  // emits the state event that changes `player.track` / `player.state`, so
  // this query sees the new play.
  $effect(() => {
    void activeTab;
    void player.track?.path;
    void player.state;
    void loadRecent();
  });

  function report(what: string, e: unknown) {
    if (e instanceof IpcUnavailableError) return;
    toast.error(`${what}: ${e instanceof Error ? e.message : String(e)}`);
  }

  async function loadRecent() {
    try {
      recent = await ipc.recentList();
      recentLoaded = true;
    } catch (e) {
      recentLoaded = true;
      if (!(e instanceof IpcUnavailableError)) {
        error = t('queue.recentFailed', { reason: e instanceof Error ? e.message : String(e) });
      }
    }
  }

  function selectTab(next: Tab, focus = false) {
    if (next !== activeTab) {
      error = null;
      closePlaylistMenu();
    }
    activeTab = next;
    if (focus) {
      queueMicrotask(() => (next === 'queue' ? queueTab : recentTab)?.focus());
    }
  }

  function onTabKeyDown(event: KeyboardEvent) {
    if (event.key === 'ArrowRight' || event.key === 'ArrowLeft') {
      event.preventDefault();
      selectTab(activeTab === 'queue' ? 'recent' : 'queue', true);
    }
  }

  function recentItem(track: RecentTrack): PlaylistItem {
    return {
      path: track.path,
      title: track.title,
      subtitle: track.subtitle,
      artwork_id: track.artwork_id,
      duration: track.duration
    };
  }

  function playRecent(index: number) {
    playlist.playList(t('queue.recent'), recent.map(recentItem), index);
  }

  function isCurrent(track: { path: string }): boolean {
    const playing = player.track?.path;
    return playing !== undefined && playing.toLowerCase() === track.path.toLowerCase();
  }

  function playedLabel(seconds: number): string {
    const elapsed = Math.max(0, Math.floor(Date.now() / 1000) - seconds);
    if (elapsed < 60) return t('time.justNow');
    if (elapsed < 3600) return t('time.minutesAgo', { count: Math.floor(elapsed / 60) });
    if (elapsed < 86_400) return t('time.hoursAgo', { count: Math.floor(elapsed / 3600) });
    const days = Math.floor(elapsed / 86_400);
    if (days <= 7) return t('time.daysAgo', { count: days });
    return formatDate(seconds, {
      month: 'short',
      day: 'numeric'
    });
  }

  async function clearRecent() {
    const pending = pendingClear;
    if (!pending || pending.kind !== 'recent' || pending.busy) return;
    pendingClear = { ...pending, busy: true, error: null };
    try {
      await ipc.recentClear();
      recent = [];
      error = null;
      toast.success(t('queue.recentCleared'));
      pendingClear = null;
    } catch (e) {
      if (e instanceof IpcUnavailableError) {
        pendingClear = null;
        return;
      }
      pendingClear = {
        kind: 'recent',
        busy: false,
        error: t('queue.recentClearFailed', { reason: e instanceof Error ? e.message : String(e) })
      };
    }
  }

  async function clearQueue() {
    const pending = pendingClear;
    if (!pending || pending.kind !== 'queue' || pending.busy) return;
    pendingClear = { ...pending, busy: true, error: null };
    try {
      playlist.apply(await ipc.queueClear());
      error = null;
      toast.success(t('queue.cleared'));
      pendingClear = null;
    } catch (e) {
      if (e instanceof IpcUnavailableError) {
        playlist.clear();
        pendingClear = null;
        return;
      }
      pendingClear = {
        kind: 'queue',
        busy: false,
        error: t('queue.clearFailed', { reason: e instanceof Error ? e.message : String(e) })
      };
    }
  }

  function askClear(kind: 'queue' | 'recent') {
    pendingClear = { kind, busy: false, error: null };
  }

  function samePath(a: string, b: string): boolean {
    return a.toLowerCase() === b.toLowerCase();
  }

  function openPlaylistMenu(item: PlaylistItem, event: MouseEvent) {
    if (menuTrack && samePath(menuTrack.path, item.path)) {
      closePlaylistMenu();
      return;
    }
    menuTrack = item;
    menuAnchor = event.currentTarget as HTMLElement;
  }

  function menuOpenFor(path: string): boolean {
    return menuTrack !== null && samePath(menuTrack.path, path);
  }

  function closePlaylistMenu() {
    menuTrack = null;
    menuAnchor = null;
  }

  async function savePlaylist() {
    const name = saveName.trim();
    if (!name || playlist.items.length === 0) return;
    try {
      await ipc.playlistCreate(name, playlist.items);
      saveName = '';
      error = null;
      toast.success(t('playlist.saved', { name }));
    } catch (e) {
      report(t('playlist.saveFailed'), e);
    }
  }

  async function exportQueue() {
    if (!pickers) return;
    try {
      const path = await ipc.pickSaveFile('queue.m3u');
      if (path === null) return;
      await ipc.queueExport(path);
      error = null;
      toast.success(t('queue.exported', { file: path }));
    } catch (e) {
      report(t('queue.exportFailed'), e);
    }
  }

  function playAt(index: number) {
    playlist.playAt(index);
  }

  function removeTrack(index: number, item: PlaylistItem) {
    const wasCurrent = index === playlist.index;
    playlist.removeAt(index);
    toast.info(
      wasCurrent
        ? t('queue.removedPlaying', { title: item.title })
        : t('queue.removed', { title: item.title })
    );
  }
</script>

<div class="screen">
  <header class="head">
    <h1>{t('nav.queue')}</h1>
    <p>
      {#if activeTab === 'queue'}
        {#if playlist.items.length > 0}
          {tn('count.tracks', playlist.items.length)}
          {#if totalDuration > 0}· {formatTime(totalDuration)}{/if}
          {#if playlist.source}· {playlist.source}{/if}
        {:else}
          {t('queue.nothing')}
        {/if}
      {:else if recent.length > 0}
        {tn('queue.recentCount', recent.length)}
      {:else if recentLoaded}
        {t('queue.recentNone')}
      {:else}
        {t('common.loading')}
      {/if}
    </p>
  </header>

  <div class="tabs" role="tablist" aria-label={t('queue.views')}>
    <button
      bind:this={queueTab}
      class="tab"
      class:on={activeTab === 'queue'}
      role="tab"
      id="queue-tab"
      aria-selected={activeTab === 'queue'}
      aria-controls="queue-panel"
      tabindex={activeTab === 'queue' ? 0 : -1}
      onclick={() => selectTab('queue')}
      onkeydown={onTabKeyDown}
    >
      {t('nav.queue')}
      <span class="count">{playlist.items.length}</span>
    </button>
    <button
      bind:this={recentTab}
      class="tab"
      class:on={activeTab === 'recent'}
      role="tab"
      id="recent-tab"
      aria-selected={activeTab === 'recent'}
      aria-controls="recent-panel"
      tabindex={activeTab === 'recent' ? 0 : -1}
      onclick={() => selectTab('recent')}
      onkeydown={onTabKeyDown}
    >
      {t('queue.recent')}
      <span class="count">{recentLoaded ? recent.length : '…'}</span>
    </button>
  </div>

  {#if error}
    <p class="error" role="alert">{error}</p>
  {/if}

  {#if activeTab === 'queue'}
    <div class="panel" id="queue-panel" role="tabpanel" aria-labelledby="queue-tab">
      <div class="toolbar">
        <TransportModes show="both" />
        <div class="spacer"></div>
        <button
          class="act"
          disabled={playlist.items.length === 0}
          onclick={() => askClear('queue')}
          title={t('queue.clearHint')}
        >
          {t('queue.clear')}
        </button>
        {#if pickers}
          <button
            class="act"
            disabled={playlist.items.length === 0}
            onclick={exportQueue}
            title={t('queue.exportHint')}
          >
            {t('common.export')}
          </button>
        {/if}
      </div>

      <div class="toolbar">
        <input
          class="name"
          type="text"
          bind:value={saveName}
          placeholder={t('queue.playlistName')}
          spellcheck="false"
          aria-label={t('playlist.name')}
          onkeydown={(e) => {
            if (e.key === 'Enter') void savePlaylist();
          }}
        />
        <button
          class="act"
          disabled={saveName.trim() === '' || playlist.items.length === 0}
          onclick={savePlaylist}
        >
          {t('queue.saveAsPlaylist')}
        </button>
      </div>

      {#if playlist.items.length === 0}
        <div class="empty">
          <Icon name="queue" size={36} weight={1.4} />
          <p>{t('queue.empty')}</p>
          <button class="link" onclick={() => ui.go('songs')}>{t('queue.playFromSongs')}</button>
        </div>
      {:else}
        <VirtualList
          items={playlist.items}
          {rowHeight}
          label={t('queue.list')}
          key={(item: PlaylistItem, index: number) => `${item.path}#${index}`}
        >
          {#snippet row(item: PlaylistItem, index: number)}
            {@const current = index === playlist.index}
            <div class="row" class:current>
              <button class="play" onclick={() => playAt(index)} title={item.path}>
                <span class="num">
                  {#if current}
                    <Icon name={player.isPlaying ? 'pause' : 'play'} size={14} />
                  {:else}
                    {index + 1}
                  {/if}
                </span>
                <Artwork artworkId={item.artwork_id} size={artSize} />
                <span class="main">
                  <span class="title truncate">{item.title}</span>
                  {#if item.subtitle}
                    <span class="artist truncate">{item.subtitle}</span>
                  {/if}
                </span>
                <span class="time">{item.duration > 0 ? formatTime(item.duration) : ''}</span>
              </button>
              <button
                class="iconbtn more"
                onclick={(e) => openPlaylistMenu(item, e)}
                aria-label={t('playlist.addTrack', { track: item.title })}
                aria-haspopup="menu"
                aria-expanded={menuOpenFor(item.path)}
                title={t('playlist.add')}
              >
                <Icon name="more" size={16} />
              </button>
              <button
                class="iconbtn up"
                disabled={index === 0}
                onclick={() => playlist.move(index, index - 1)}
                aria-label={t('common.moveUpItem', { title: item.title })}
                title={t('common.moveUp')}
              >
                <Icon name="chevronDown" size={14} />
              </button>
              <button
                class="iconbtn"
                disabled={index === playlist.items.length - 1}
                onclick={() => playlist.move(index, index + 1)}
                aria-label={t('common.moveDownItem', { title: item.title })}
                title={t('common.moveDown')}
              >
                <Icon name="chevronDown" size={14} />
              </button>
              <button
                class="iconbtn danger"
                onclick={() => removeTrack(index, item)}
                aria-label={t('queue.removeItem', { title: item.title })}
                title={current ? t('queue.removePlaying') : t('queue.remove')}
              >
                <Icon name="close" size={14} />
              </button>
            </div>
          {/snippet}
        </VirtualList>
      {/if}
    </div>
  {:else}
    <div class="panel" id="recent-panel" role="tabpanel" aria-labelledby="recent-tab">
      <div class="toolbar">
        <span class="note">{t('queue.history')}</span>
        <div class="spacer"></div>
        <button
          class="act danger"
          disabled={recent.length === 0}
          onclick={() => askClear('recent')}
          title={t('queue.recentClearHint')}
        >
          {t('queue.recentClear')}
        </button>
      </div>

      {#if !recentLoaded}
        <div class="empty">
          <p>{t('common.loading')}</p>
        </div>
      {:else if recent.length === 0}
        <div class="empty">
          <Icon name="track" size={36} weight={1.4} />
          <p>{t('queue.recentNone')}</p>
          <button class="link" onclick={() => ui.go('songs')}>{t('queue.playFromSongs')}</button>
        </div>
      {:else}
        <VirtualList
          items={recent}
          {rowHeight}
          label={t('queue.recent')}
          key={(item: RecentTrack, index: number) => `${item.path}#${index}`}
        >
          {#snippet row(item: RecentTrack, index: number)}
            {@const current = isCurrent(item)}
            <div class="row" class:current>
              <button class="play" onclick={() => playRecent(index)} title={item.path}>
                <span class="num">
                  {#if current}
                    <Icon name={player.isPlaying ? 'pause' : 'play'} size={14} />
                  {:else}
                    {index + 1}
                  {/if}
                </span>
                <Artwork artworkId={item.artwork_id} size={artSize} />
                <span class="main">
                  <span class="title truncate">{item.title}</span>
                  {#if item.subtitle}
                    <span class="artist truncate">{item.subtitle}</span>
                  {/if}
                </span>
                <span class="when">{playedLabel(item.played_at)}</span>
                <span class="time">{item.duration > 0 ? formatTime(item.duration) : ''}</span>
              </button>
              <button
                class="iconbtn more"
                onclick={(e) => openPlaylistMenu(recentItem(item), e)}
                aria-label={t('playlist.addTrack', { track: item.title })}
                aria-haspopup="menu"
                aria-expanded={menuOpenFor(item.path)}
                title={t('playlist.add')}
              >
                <Icon name="more" size={16} />
              </button>
            </div>
          {/snippet}
        </VirtualList>
      {/if}
    </div>
  {/if}
</div>

{#if menuTrack}
  <AddToPlaylistMenu
    anchor={menuAnchor}
    item={menuTrack}
    onClose={closePlaylistMenu}
    onAdded={() => {
      error = null;
    }}
  />
{/if}

{#if pendingClear?.kind === 'queue'}
  <ConfirmDialog
    title={t('queue.clearAsk')}
    message={tn('queue.clearWarn', playlist.items.length)}
    confirmLabel={t('queue.clear')}
    busy={pendingClear.busy}
    error={pendingClear.error}
    onConfirm={clearQueue}
    onCancel={() => (pendingClear = null)}
  />
{:else if pendingClear?.kind === 'recent'}
  <ConfirmDialog
    title={t('queue.recentClearAsk')}
    message={t('queue.recentClearWarn', { count: recent.length })}
    confirmLabel={t('queue.recentClear')}
    busy={pendingClear.busy}
    error={pendingClear.error}
    onConfirm={clearRecent}
    onCancel={() => (pendingClear = null)}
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
      opacity var(--t-fast) var(--ease-out);
  }

  .act:hover:not(:disabled) {
    background: var(--bg-hover);
  }

  .act.danger:hover:not(:disabled) {
    color: var(--danger);
  }

  .act:disabled {
    opacity: 0.45;
  }

  .note {
    font-size: 12px;
    color: var(--text-faint);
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

  .link {
    font-size: 12.5px;
    font-weight: 600;
    color: var(--accent);
  }

  .link:hover {
    text-decoration: underline;
  }

  .row {
    display: flex;
    align-items: center;
    gap: 4px;
    height: 100%;
    padding-inline: 10px 4px;
    border-radius: var(--r-sm);
    color: var(--text-muted);
    transition: background var(--t-fast) var(--ease-out);
  }

  .row:hover {
    background: var(--bg-hover);
    color: var(--text);
  }

  .row.current {
    background: var(--bg-selected);
    color: var(--accent);
  }

  .play {
    flex: 1;
    min-width: 0;
    height: 100%;
    display: flex;
    align-items: center;
    gap: 10px;
    text-align: left;
    color: inherit;
  }

  .num {
    flex: none;
    width: 38px;
    font-size: 11.5px;
    font-variant-numeric: tabular-nums;
    color: var(--text-faint);
    text-align: right;
  }

  .row.current .num {
    color: inherit;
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

  .when {
    flex: none;
    width: 72px;
    text-align: right;
    font-size: 11.5px;
    color: var(--text-faint);
    font-variant-numeric: tabular-nums;
  }

  .time {
    flex: none;
    width: 46px;
    text-align: right;
    font-size: 11.5px;
    font-variant-numeric: tabular-nums;
    color: var(--text-faint);
  }

  .iconbtn {
    flex: none;
    display: grid;
    place-items: center;
    width: max(26px, var(--hit-min));
    height: max(26px, var(--hit-min));
    border-radius: var(--r-xs);
    color: var(--text-muted);
    opacity: 0;
    /* A finger does not hover first, so a key that is not drawn must not be
       there to press either: one of them removes the song. `data-touched`
       below is the other half — see stores/input.svelte.ts. */
    pointer-events: none;
    transition:
      opacity var(--t-fast) var(--ease-out),
      background var(--t-fast) var(--ease-out),
      color var(--t-fast) var(--ease-out);
  }

  /* The edit keys exist on hover/focus: a queue you need to rearrange is
     one you are looking at, and permanent keys would spend the row's width
     on chrome. Keyboard users tab onto them, which the focus rule reveals
     the same way. */
  :global(:root:not([data-touched])) .row:hover .iconbtn,
  :global(:root:not([data-touched])) .row:focus-within .iconbtn,
  :global([data-input='touch']) .iconbtn {
    opacity: 1;
    pointer-events: auto;
  }

  @media (any-pointer: coarse) {
    .iconbtn {
      opacity: 1;
      pointer-events: auto;
    }
  }

  /* Four finger-sized keys leave a narrow row no room for its title, which is
     the one thing in it that has to stay. */
  @media (width < 620px) {
    :global([data-input='touch']) .row {
      gap: 0;
    }

    :global([data-input='touch']) .row .iconbtn {
      width: 36px;
    }

    :global([data-input='touch']) .row .num {
      width: 24px;
    }

    :global([data-input='touch']) .row .time,
    :global([data-input='touch']) .row .play :global([data-artwork]) {
      display: none;
    }
  }

  .iconbtn:hover:not(:disabled) {
    background: var(--bg-hover);
    color: var(--text);
  }

  .iconbtn:disabled {
    opacity: 0.25;
  }

  .iconbtn.danger:hover {
    color: var(--danger);
  }

  /* The add-to-playlist key is a per-row action rather than an edit key
     shown only while hovering: it stays visible, quieter than the text, so
     the menu is discoverable before a pointer passes over the list. */
  .iconbtn.more {
    opacity: 0.72;
    pointer-events: auto;
  }

  /* The set has a down chevron and no up one; the up key is the same glyph
     turned. A static transform, not an animation. */
  .iconbtn.up :global(svg) {
    transform: rotate(180deg);
  }

  .truncate {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
</style>
