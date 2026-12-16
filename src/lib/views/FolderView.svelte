<script lang="ts">
  /** Browse the filesystem a directory at a time, and show what the library
   *  knows about what is in it.
   *
   *  Two sources, each answering what only it can. The directory listing is the
   *  truth about which files are *there* — including ones the scanner has not
   *  reached, or will never index. The library is the truth about what each
   *  file *is*: title, artist, album, and the thumbnail key for its cover. So
   *  the list is built from the listing and enriched from the library, rather
   *  than being one or the other: a folder never loses a file because it is
   *  unindexed, and never shows a file name where a real title exists.
   *
   *  A directory outside every configured music folder has no rows to enrich
   *  with, and says so rather than quietly showing file names as if that were
   *  all these files had. */

  import Icon from '../icons/Icon.svelte';
  import ScanStatus from '../ScanStatus.svelte';
  import TrackList from '../TrackList.svelte';
  import { ipc, IpcUnavailableError, type FolderDir, type FolderEntry } from '../ipc';
  import type { LibraryTrack } from '../ipc';
  import { library } from '../stores/library.svelte';
  import { settings } from '../stores/settings.svelte';
  import { ui } from '../stores/ui.svelte';

  let path = $state(settings.lastFolder ?? '');
  /** The directory this view is showing, as the backend spelled it. */
  let entries = $state<FolderEntry[]>([]);
  let dirs = $state<FolderDir[]>([]);
  let parent = $state<string | null>(null);
  let loadedPath = $state<string | null>(null);
  let loading = $state(false);
  let error = $state<string | null>(null);
  let truncated = $state(false);
  let adding = $state(false);
  let addError = $state<string | null>(null);

  /** Library rows for this directory, by lowercased path.
   *
   *  Lowercased because the two sides are spelled by different people: the
   *  scanner stored whatever casing its walk produced from a configured root,
   *  and this listing carries whatever casing the user typed to get here.
   *  Windows considers those the same file and so must this lookup. */
  const indexed = $derived.by(() => {
    const byPath = new Map<string, LibraryTrack>();
    for (const row of library.folderRows) byPath.set(row.path.toLowerCase(), row);
    return byPath;
  });

  /** One row per file in the directory, carrying tags where the library has
   *  them. A file with no row keeps its name as a title and leaves everything
   *  else blank — the same rule the scanner follows, rather than guessing an
   *  artist out of the file name. */
  const rows = $derived(
    entries.map((entry, index) => indexed.get(entry.path.toLowerCase()) ?? placeholder(entry, index))
  );

  function placeholder(entry: FolderEntry, index: number): LibraryTrack {
    return {
      // Negative, so a synthesized row can never collide with a database id in
      // the list's keying.
      id: -(index + 1),
      path: entry.path,
      title: entry.name,
      artist: '',
      album_artist: '',
      album: '',
      genre: '',
      year: null,
      track_no: null,
      track_total: null,
      disc_no: null,
      disc_total: null,
      duration: 0,
      sample_rate: 0,
      bit_depth: 0,
      channels: 0,
      codec: entry.extension,
      artwork_id: null
    };
  }

  /** Rows matching the search box, which filters on what is shown: a real
   *  title and artist once they exist, the file name before that. */
  const visible = $derived.by(() => {
    const q = ui.query.trim().toLowerCase();
    if (!q) return rows;
    return rows.filter(
      (row) =>
        row.title.toLowerCase().includes(q) ||
        row.artist.toLowerCase().includes(q) ||
        row.album.toLowerCase().includes(q)
    );
  });

  /** How many of this directory's files the library has a row for. */
  const enriched = $derived(rows.filter((row) => row.id > 0).length);

  const folderName = $derived(
    loadedPath === null ? '' : (segments(loadedPath).at(-1)?.name ?? loadedPath)
  );

  /** The path split into cumulative, clickable steps.
   *
   *  A UNC path's first step is `\\server\share`: the two leading separators
   *  and the share are one indivisible root, and offering `\\server` as
   *  somewhere to go would offer a directory that cannot be listed. */
  function segments(target: string): Array<{ name: string; path: string }> {
    const unc = target.startsWith('\\\\');
    const parts = target.replace(/[\\/]+$/, '').split(/[\\/]+/).filter((part) => part !== '');
    if (parts.length === 0) return [];

    const steps: Array<{ name: string; path: string }> = [];
    if (unc) {
      const root = `\\\\${parts.slice(0, 2).join('\\')}`;
      steps.push({ name: root, path: root });
      parts.splice(0, 2);
    }

    for (const part of parts) {
      const previous = steps.at(-1);
      // A bare drive letter needs its separator back: `C:` names the current
      // directory on that drive, `C:\` names its root.
      steps.push({
        name: part,
        path: previous === undefined ? `${part}\\` : `${previous.path.replace(/\\$/, '')}\\${part}`
      });
    }
    return steps;
  }

  async function open(target: string) {
    const trimmed = target.trim();
    if (!trimmed) return;

    loading = true;
    error = null;
    addError = null;
    try {
      const listing = await ipc.listFolder(trimmed);
      entries = listing.entries;
      dirs = listing.dirs;
      parent = listing.parent;
      loadedPath = listing.path;
      truncated = listing.truncated;
      path = listing.path;
      settings.setLastFolder(listing.path);
      ui.query = '';
      // The listing is on screen now; the library's rows for it follow. The
      // store owns that call so a scan finishing refreshes these rows without
      // the view asking again.
      void library.loadFolder(listing.path);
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

  /** Put this folder in the library, which is what makes tags and artwork
   *  exist for it. The scan starts on the Rust side; `watchScan` below fills
   *  the rows in as it runs. */
  async function addToLibrary() {
    if (loadedPath === null) return;
    adding = true;
    addError = null;
    try {
      await settings.addFolder(loadedPath);
      await library.loadFolder(loadedPath);
    } catch (e) {
      if (!(e instanceof IpcUnavailableError)) {
        addError = String(e);
        console.error('library_add_folder failed', e);
      }
    } finally {
      adding = false;
    }
  }

  // Restore the last folder on first mount so the app opens where it left off.
  $effect(() => {
    if (loadedPath === null && settings.lastFolder && !loading && !error) {
      void open(settings.lastFolder);
    }
  });

  // Follow a running scan while this screen is open, so rows appear as they
  // are written rather than after a manual refresh. The teardown stops the
  // poll and stops the store reloading a directory nothing is showing.
  $effect(() => {
    const stop = library.watchScan();
    return () => {
      stop();
      library.closeFolder();
    };
  });
</script>

<div class="folder">
  <header class="head">
    <div class="title">
      <h1>{folderName || 'Folders'}</h1>
      <p>
        {#if loadedPath}
          {visible.length} of {entries.length} playable
          {entries.length === 1 ? 'file' : 'files'}
          {#if library.folderIndexed && enriched < entries.length}
            · {enriched} tagged
          {/if}
        {:else}
          Point Auvyrix at a folder of music.
        {/if}
      </p>
    </div>
  </header>

  {#if loadedPath}
    <nav class="crumbs" aria-label="Folder path">
      <button
        class="up"
        onclick={() => parent && open(parent)}
        disabled={parent === null || loading}
        aria-label="Go to the parent folder"
        title="Parent folder"
      >
        <Icon name="chevronRight" size={15} />
      </button>
      {#each segments(loadedPath) as step, index (step.path)}
        {#if index > 0}<span class="sep" aria-hidden="true">/</span>{/if}
        <button
          class="crumb"
          class:current={step.path === loadedPath}
          onclick={() => open(step.path)}
          disabled={loading}
        >
          {step.name}
        </button>
      {/each}
    </nav>
  {/if}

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

  {#if loadedPath && !library.folderIndexed && !library.folderLoading && entries.length > 0}
    <div class="offer">
      <Icon name="album" size={16} />
      <p>
        This folder is not in your library, so its titles, artists and cover art are unread.
        Adding it indexes the tags and artwork already inside these files.
      </p>
      <button class="add" onclick={addToLibrary} disabled={adding}>
        {adding ? 'Adding…' : 'Add to library'}
      </button>
    </div>
  {/if}

  {#if addError}
    <p class="error" role="alert">{addError}</p>
  {/if}

  <ScanStatus detail="Rows fill in as it runs." />

  {#if truncated}
    <p class="note">
      This folder holds more entries than the listing cap; only the first batch is shown.
    </p>
  {/if}

  {#if entries.length > 0}
    <div class="search">
      <Icon name="search" size={15} />
      <input
        type="text"
        bind:value={ui.query}
        placeholder="Filter by title, artist or album"
        spellcheck="false"
        aria-label="Filter tracks"
      />
    </div>
  {/if}

  {#if dirs.length > 0}
    <div class="dirs" aria-label="Subfolders">
      {#each dirs as dir (dir.path)}
        <button class="dir" onclick={() => open(dir.path)} disabled={loading}>
          <Icon name="folder" size={15} />
          <span class="truncate">{dir.name}</span>
        </button>
      {/each}
    </div>
  {/if}

  <div class="list">
    {#if visible.length > 0}
      <TrackList
        tracks={visible}
        source={folderName || loadedPath || 'Folder'}
        showArtwork
        showArtist
        label="Folder tracks"
      />
    {:else if entries.length === 0 && !loading && loadedPath !== null}
      <div class="empty">
        <Icon name="track" size={36} weight={1.4} />
        <p>No playable files in this folder.</p>
      </div>
    {:else if entries.length === 0 && !loading}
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

  /* --- breadcrumb --- */

  .crumbs {
    display: flex;
    align-items: center;
    gap: 4px;
    flex: none;
    min-width: 0;
    overflow-x: auto;
    scrollbar-width: none;
    font-size: 12px;
  }

  .crumb {
    flex: none;
    padding: 3px 7px;
    border-radius: var(--r-xs);
    color: var(--text-muted);
    white-space: nowrap;
    transition: background var(--t-fast) var(--ease-out), color var(--t-fast) var(--ease-out);
  }

  .crumb:hover:not(:disabled) {
    background: var(--bg-hover);
    color: var(--text);
  }

  .crumb.current {
    color: var(--text);
    font-weight: 600;
  }

  .sep {
    flex: none;
    color: var(--text-faint);
  }

  .up {
    flex: none;
    display: grid;
    place-items: center;
    width: 24px;
    height: 24px;
    border-radius: var(--r-xs);
    color: var(--text-muted);
    /* Pointing up, from the one chevron in the set. */
    rotate: -90deg;
    transition: background var(--t-fast) var(--ease-out), color var(--t-fast) var(--ease-out);
  }

  .up:hover:not(:disabled) {
    background: var(--bg-hover);
    color: var(--text);
  }

  .up:disabled {
    opacity: 0.3;
    cursor: default;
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

  /* --- the offer to index --- */

  .offer {
    display: flex;
    align-items: center;
    gap: 11px;
    flex: none;
    padding: 10px 12px;
    border: 1px solid var(--border);
    border-radius: var(--r-md);
    background: var(--bg-surface);
    color: var(--text-muted);
  }

  .offer p {
    flex: 1;
    min-width: 0;
    margin: 0;
    font-size: 12.5px;
  }

  .add {
    flex: none;
    padding: 0 14px;
    height: calc(var(--ctl-size) - 6px);
    border-radius: var(--r-sm);
    background: var(--accent);
    color: var(--on-accent);
    font-size: 12.5px;
    font-weight: 600;
    white-space: nowrap;
    transition: scale var(--t-fast) var(--ease-spring);
  }

  .add:active:not(:disabled) {
    scale: var(--press-scale);
  }

  .add:disabled {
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

  /* --- subfolders --- */

  .dirs {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    flex: none;
    /* Bounded so a folder of a hundred subfolders cannot push the tracks off
       the screen; it scrolls instead. */
    max-height: 124px;
    overflow-y: auto;
  }

  .dir {
    display: flex;
    align-items: center;
    gap: 7px;
    max-width: 240px;
    padding: 6px 11px;
    border: 1px solid var(--border);
    border-radius: var(--r-sm);
    background: var(--bg-surface);
    color: var(--text-muted);
    font-size: 12.5px;
    transition: background var(--t-fast) var(--ease-out), color var(--t-fast) var(--ease-out);
  }

  .dir:hover:not(:disabled) {
    background: var(--bg-hover);
    color: var(--text);
  }

  /* --- list --- */

  .list {
    position: relative;
    /* A column, not a block: the virtual list's viewport sizes itself with
       `flex: 1; min-height: 0`, which a block parent ignores. Without this the
       viewport grew to its spacer's full height — 294 tracks is 15,000 px — so
       nothing scrolled inside it, `clientHeight` reported the whole list, and
       every row rendered with its artwork at once while the page itself
       scrolled the header out of view. */
    display: flex;
    flex-direction: column;
    flex: 1;
    min-height: 0;
    margin-inline: -6px;
    padding-inline: 6px;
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
