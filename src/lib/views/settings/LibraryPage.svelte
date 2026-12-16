<script lang="ts">
  /** Music folders and the index built from them.
   *
   *  Adding a folder is a grant of filesystem access: the Rust side widens the
   *  asset-protocol scope to exactly these paths, so the list is explicit
   *  rather than inferred from what has been played. See `docs/settings.md`. */

  import SettingsPage from '../../settings/SettingsPage.svelte';
  import SettingRow from '../../settings/SettingRow.svelte';
  import Icon from '../../icons/Icon.svelte';
  import { scanStatusText } from '../../ScanStatus.svelte';
  import { settings } from '../../stores/settings.svelte';
  import { library } from '../../stores/library.svelte';
  import { ipc, IpcUnavailableError } from '../../ipc';

  let newFolder = $state('');
  let libraryError = $state<string | null>(null);
  let busy = $state(false);

  // No `library.watchScan()` here. It hands back a per-caller timer, and
  // `SettingsView` — this page's parent, mounted for as long as this page is —
  // already holds one for the root summary. A second would poll twice and call
  // `invalidate()` twice when a scan finished.

  async function addFolder() {
    const path = newFolder.trim();
    if (!path || busy) return;
    busy = true;
    libraryError = null;
    try {
      await settings.addFolder(path);
      newFolder = '';
      // Adding a folder starts a scan on the Rust side; the browse lists and
      // the artwork memo are stale from this moment.
      library.invalidate();
    } catch (e) {
      libraryError =
        e instanceof IpcUnavailableError
          ? 'Music folders need the desktop app; they are unavailable in a browser.'
          : String(e);
    } finally {
      busy = false;
    }
  }

  async function removeFolder(path: string) {
    if (busy) return;
    busy = true;
    libraryError = null;
    try {
      await settings.removeFolder(path);
      library.invalidate();
    } catch (e) {
      if (!(e instanceof IpcUnavailableError)) libraryError = String(e);
    } finally {
      busy = false;
    }
  }

  async function rescan() {
    libraryError = null;
    try {
      await ipc.scanLibrary();
      await library.refreshStatus();
    } catch (e) {
      if (!(e instanceof IpcUnavailableError)) libraryError = String(e);
    }
  }

  /** Hours and minutes of audio, or null when the library is empty. */
  const libraryDuration = $derived.by(() => {
    const seconds = library.stats?.duration ?? 0;
    if (seconds <= 0) return null;
    const hours = Math.floor(seconds / 3600);
    const minutes = Math.round((seconds % 3600) / 60);
    return hours > 0 ? `${hours} h ${minutes} min` : `${minutes} min`;
  });

  /** One line describing the library, or what it is doing. */
  const libraryStatus = $derived.by(() => {
    const scanning = scanStatusText(library.scan);
    if (scanning) return scanning;
    if (!library.stats || library.stats.tracks === 0) return 'Nothing indexed yet';
    const parts = [
      `${library.stats.tracks} ${library.stats.tracks === 1 ? 'track' : 'tracks'}`,
      `${library.stats.albums} ${library.stats.albums === 1 ? 'album' : 'albums'}`,
      `${library.stats.artists} ${library.stats.artists === 1 ? 'artist' : 'artists'}`
    ];
    if (libraryDuration) parts.push(libraryDuration);
    return parts.join(' · ');
  });
</script>

<SettingsPage
  title="Library"
  blurb="Folders the scanner indexes and watches. Auvyrix reads audio and artwork from these paths and nowhere else."
>
  <SettingRow
    label="Music folders"
    description="Scanned on demand, then watched: files added or re-tagged while Auvyrix runs are picked up on their own."
    stacked
  >
    <div class="folders">
      {#if settings.folders.length > 0}
        <ul>
          {#each settings.folders as folder (folder)}
            <li>
              <Icon name="folder" size={15} />
              <span class="path" title={folder}>{folder}</span>
              <button
                type="button"
                class="remove"
                onclick={() => removeFolder(folder)}
                disabled={busy}
                aria-label="Remove {folder} and forget its tracks"
              >
                <Icon name="close" size={14} />
              </button>
            </li>
          {/each}
        </ul>
      {/if}

      <form
        class="picker"
        onsubmit={(e) => {
          e.preventDefault();
          addFolder();
        }}
      >
        <Icon name="plus" size={16} />
        <input
          type="text"
          bind:value={newFolder}
          placeholder="C:\Users\you\Music"
          spellcheck="false"
          autocomplete="off"
          aria-label="Music folder to add"
        />
        <button type="submit" class="go" disabled={busy || newFolder.trim() === ''}>Add</button>
      </form>

      {#if libraryError}
        <p class="error" role="alert">{libraryError}</p>
      {/if}
    </div>
  </SettingRow>

  <SettingRow label="Indexed" description={libraryStatus}>
    {#if library.scanning}
      <button type="button" class="go" onclick={() => ipc.cancelScan()}>Stop</button>
    {:else}
      <button
        type="button"
        class="go"
        onclick={rescan}
        disabled={settings.folders.length === 0}
        title={settings.folders.length === 0 ? 'Add a music folder first' : 'Rescan now'}
      >
        Rescan
      </button>
    {/if}
  </SettingRow>
</SettingsPage>

<style>
  .folders {
    display: flex;
    flex-direction: column;
    gap: 8px;
    width: 100%;
  }

  .folders ul {
    display: flex;
    flex-direction: column;
    gap: 4px;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .folders li {
    display: flex;
    align-items: center;
    gap: 9px;
    padding: 0 6px 0 10px;
    height: var(--ctl-size);
    border: 1px solid var(--border);
    border-radius: var(--r-sm);
    background: var(--bg-base);
    color: var(--text-faint);
  }

  .path {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: 12.5px;
    color: var(--text);
  }

  .remove {
    flex: none;
    display: grid;
    place-items: center;
    width: 26px;
    height: 26px;
    border-radius: var(--r-sm);
    color: var(--text-faint);
    transition:
      background var(--t-fast) var(--ease-out),
      color var(--t-fast) var(--ease-out);
  }

  .remove:hover:not(:disabled) {
    background: var(--bg-hover);
    color: var(--text);
  }

  .picker {
    display: flex;
    align-items: center;
    gap: 9px;
    padding: 0 6px 0 10px;
    height: var(--ctl-size);
    border: 1px solid var(--border);
    border-radius: var(--r-sm);
    background: var(--bg-base);
    color: var(--text-faint);
  }

  .picker input {
    flex: 1;
    min-width: 0;
    border: 0;
    background: none;
    outline: none;
    font: inherit;
    font-size: 12.5px;
    color: var(--text);
  }

  .picker input::placeholder {
    color: var(--text-faint);
  }

  .go {
    flex: none;
    padding: 0 12px;
    height: calc(var(--ctl-size) - 8px);
    border-radius: calc(var(--r-sm) - 2px);
    background: var(--bg-selected);
    font-size: 12.5px;
    font-weight: 500;
    color: var(--accent);
    transition: scale var(--t-fast) var(--ease-spring);
  }

  .go:active:not(:disabled) {
    scale: var(--press-scale);
  }

  .go:disabled,
  .remove:disabled {
    opacity: 0.45;
    cursor: default;
  }

  .error {
    margin: 0;
    font-size: 12px;
    color: var(--danger);
  }
</style>
