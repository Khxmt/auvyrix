<script lang="ts">
  /** Browse one folder and play what is in it.
   *
   *  Phase 1 scope: no database, no tags, no artwork. The list is whatever the
   *  directory holds, named by file name. Phase 3 replaces this with the
   *  scanned library — albums, artists, real titles and embedded art.
   *
   *  The list is virtualized because a music folder is routinely thousands of
   *  files and the shell must still scroll at 60 fps. */

  import Icon from '../icons/Icon.svelte';
  import { ipc, IpcUnavailableError, type FolderEntry } from '../ipc';
  import { player } from '../stores/player.svelte';
  import { playlist, itemOfFolderEntry } from '../stores/playlist.svelte';
  import { settings } from '../stores/settings.svelte';
  import { ui } from '../stores/ui.svelte';

  let path = $state(settings.lastFolder ?? '');
  /** The directory this view is showing. The view owns its listing — with the
   *  extension and size the playlist has no use for — and hands the playlist
   *  only what it needs to play. */
  let entries = $state<FolderEntry[]>([]);
  let loadedPath = $state<string | null>(null);
  let loading = $state(false);
  let error = $state<string | null>(null);
  let truncated = $state(false);

  /** Rows matching the search box, which filters by name. */
  const visible = $derived.by(() => {
    const q = ui.query.trim().toLowerCase();
    if (!q) return entries;
    return entries.filter((e) => e.name.toLowerCase().includes(q));
  });

  // --- virtualization ---
  // Fixed row height so the scrollbar is honest about the list length, and a
  // window plus overscan so a 10k-file folder renders a few dozen nodes.
  const ROW_H = 44;
  const OVERSCAN = 8;

  let viewport: HTMLDivElement | undefined = $state();
  let scrollTop = $state(0);
  let viewportH = $state(600);

  const first = $derived(Math.max(0, Math.floor(scrollTop / ROW_H) - OVERSCAN));
  const count = $derived(Math.ceil(viewportH / ROW_H) + OVERSCAN * 2);
  const slice = $derived(visible.slice(first, first + count));

  function onScroll() {
    if (viewport) scrollTop = viewport.scrollTop;
  }

  async function open(target: string) {
    const trimmed = target.trim();
    if (!trimmed) return;

    loading = true;
    error = null;
    try {
      const listing = await ipc.listFolder(trimmed);
      entries = listing.entries;
      loadedPath = listing.path;
      playlist.setItems(listing.path, listing.entries.map(itemOfFolderEntry));
      truncated = listing.truncated;
      path = listing.path;
      settings.setLastFolder(listing.path);
      if (viewport) viewport.scrollTop = 0;
      scrollTop = 0;
    } catch (e) {
      if (e instanceof IpcUnavailableError) {
        error = 'Folder browsing needs the desktop app; it is unavailable in a browser.';
      } else {
        error = String(e);
        console.error('list_folder failed', e);
      }
    } finally {
      loading = false;
    }
  }

  // Restore the last folder on first mount so the app opens where it left off.
  $effect(() => {
    if (entries.length === 0 && settings.lastFolder && !loading && !error) {
      open(settings.lastFolder);
    }
  });

  function sizeMb(bytes: number) {
    return `${(bytes / 1_048_576).toFixed(1)} MB`;
  }
</script>

<div class="folder">
  <header class="head">
    <div class="title">
      <h1>Folders</h1>
      <p>
        {#if loadedPath}
          {visible.length} of {entries.length} playable
          {entries.length === 1 ? 'file' : 'files'}
        {:else}
          Point Auvyrix at a folder of music.
        {/if}
      </p>
    </div>
  </header>

  <form
    class="picker"
    onsubmit={(e) => {
      e.preventDefault();
      open(path);
    }}
  >
    <Icon name="folder" size={17} />
    <input
      type="text"
      bind:value={path}
      placeholder="C:\Users\you\Music"
      spellcheck="false"
      autocomplete="off"
      aria-label="Folder path"
    />
    <button type="submit" class="go" disabled={loading || path.trim() === ''}>
      {loading ? 'Opening…' : 'Open'}
    </button>
  </form>

  {#if error}
    <p class="error" role="alert">{error}</p>
  {/if}

  {#if truncated}
    <p class="note">
      This folder holds more playable files than the listing cap; only the first batch is shown.
    </p>
  {/if}

  {#if entries.length > 0}
    <div class="search">
      <Icon name="search" size={15} />
      <input
        type="text"
        bind:value={ui.query}
        placeholder="Filter by name"
        spellcheck="false"
        aria-label="Filter tracks"
      />
    </div>
  {/if}

  <div
    class="list"
    bind:this={viewport}
    bind:clientHeight={viewportH}
    onscroll={onScroll}
  >
    <!-- Spacer carries the full height so the scrollbar reflects the whole
         list, while only the visible window is in the DOM. -->
    <div class="spacer" style:height="{visible.length * ROW_H}px">
      <div class="window" style:transform="translateY({first * ROW_H}px)">
        {#each slice as entry (entry.path)}
          {@const active = player.track?.path === entry.path}
          <button
            class="row"
            class:active
            style:height="{ROW_H}px"
            onclick={() => playlist.playPath(entry.path)}
          >
            <span class="icon">
              {#if active}
                <Icon name={player.isPlaying ? 'pause' : 'play'} size={15} />
              {:else}
                <Icon name="track" size={15} />
              {/if}
            </span>
            <span class="name truncate">{entry.name}</span>
            <span class="ext">{entry.extension}</span>
            <span class="size">{sizeMb(entry.size_bytes)}</span>
          </button>
        {/each}
      </div>
    </div>

    {#if entries.length === 0 && !loading}
      <div class="empty">
        <Icon name="folder" size={36} weight={1.4} />
        <p>No folder open yet. Paste a path above and press Open.</p>
      </div>
    {:else if visible.length === 0}
      <div class="empty">
        <Icon name="search" size={36} weight={1.4} />
        <p>Nothing matches “{ui.query}”.</p>
      </div>
    {/if}
  </div>
</div>

<style>
  .folder {
    display: flex;
    flex-direction: column;
    height: 100%;
    min-height: 0;
    padding: 22px 24px 0;
    gap: 12px;
  }

  .head {
    display: flex;
    align-items: flex-end;
    justify-content: space-between;
    gap: 16px;
    flex: none;
  }

  h1 {
    font-size: 22px;
  }

  .head p {
    margin: 2px 0 0;
    font-size: 12.5px;
    color: var(--text-muted);
  }

  .picker,
  .search {
    display: flex;
    align-items: center;
    gap: 9px;
    flex: none;
    padding: 0 12px;
    height: calc(var(--ctl-size) + 6px);
    border: 1px solid var(--border);
    border-radius: var(--r-md);
    background: var(--bg-surface);
    color: var(--text-faint);
  }

  .picker:focus-within,
  .search:focus-within {
    border-color: var(--accent);
  }

  input {
    flex: 1;
    min-width: 0;
    border: 0;
    background: none;
    outline: none;
    font-size: 13px;
    color: var(--text);
  }

  input::placeholder {
    color: var(--text-faint);
  }

  .go {
    flex: none;
    padding: 0 14px;
    height: calc(var(--ctl-size) - 6px);
    border-radius: var(--r-sm);
    background: var(--accent);
    color: var(--on-accent);
    font-size: 12.5px;
    font-weight: 600;
    transition: scale var(--t-fast) var(--ease-spring);
  }

  .go:active:not(:disabled) {
    scale: var(--press-scale);
  }

  .go:disabled {
    opacity: 0.4;
    cursor: default;
  }

  .error,
  .note {
    flex: none;
    margin: 0;
    padding: 9px 12px;
    border-radius: var(--r-sm);
    font-size: 12.5px;
  }

  .error {
    background: color-mix(in oklab, var(--danger) 14%, transparent);
    color: var(--danger);
  }

  .note {
    background: var(--bg-surface);
    color: var(--text-muted);
  }

  /* --- list --- */

  .list {
    position: relative;
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    margin-inline: -6px;
    padding-inline: 6px;
  }

  .spacer {
    position: relative;
  }

  .window {
    position: absolute;
    inset-inline: 0;
    top: 0;
    /* Only transform is animated/offset here; translating the window rather
       than setting `top` keeps scrolling on the compositor. */
    will-change: transform;
  }

  .row {
    display: flex;
    align-items: center;
    gap: 12px;
    width: 100%;
    padding-inline: 10px;
    border-radius: var(--r-sm);
    text-align: left;
    color: var(--text-muted);
    transition: background var(--t-fast) var(--ease-out), color var(--t-fast) var(--ease-out);
  }

  .row:hover {
    background: var(--bg-hover);
    color: var(--text);
  }

  .row.active {
    background: var(--bg-selected);
    color: var(--accent);
  }

  .icon {
    display: grid;
    place-items: center;
    width: 22px;
    flex: none;
  }

  .name {
    flex: 1;
    min-width: 0;
    font-size: 13.5px;
    font-weight: 500;
  }

  .ext {
    flex: none;
    padding: 2px 7px;
    border: 1px solid var(--border);
    border-radius: var(--r-xs);
    font-size: 10px;
    font-weight: 700;
    letter-spacing: 0.05em;
    text-transform: uppercase;
    color: var(--text-faint);
  }

  .size {
    flex: none;
    width: 72px;
    text-align: right;
    font-size: 11.5px;
    font-variant-numeric: tabular-nums;
    color: var(--text-faint);
  }

  .empty {
    position: absolute;
    inset: 0;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 10px;
    color: var(--text-faint);
    pointer-events: none;
  }

  .empty p {
    margin: 0;
    font-size: 13px;
  }
</style>
