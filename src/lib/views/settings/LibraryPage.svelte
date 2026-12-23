<script lang="ts">
  /** Music folders and the index built from them.
   *
   *  Adding a folder is a grant of filesystem access: the Rust side widens the
   *  asset-protocol scope to exactly these paths, so the list is explicit
   *  rather than inferred from what has been played. See `docs/settings.md`.
   *
   *  Several folders can be added in one gesture (one path per line, or the
   *  shell picker repeatedly): the backend persists them together, skips the
   *  ones already covered, and starts one scan. That scan — and every rescan —
   *  reports back through `library.scan`: a phase, live counters, the path it
   *  is currently on, and the tail of its log, polled by the store. This page
   *  only renders what the scanner reports; it computes no counts of its own
   *  beyond the percentage the counters already imply. */

  import { t, tn } from '../../i18n/index.svelte';
  import SettingsPage from '../../settings/SettingsPage.svelte';
  import SettingRow from '../../settings/SettingRow.svelte';
  import Icon from '../../icons/Icon.svelte';
  import { scanProgressFraction, scanStatusText } from '../../ScanStatus.svelte';
  import { settings } from '../../stores/settings.svelte';
  import { library } from '../../stores/library.svelte';
  import { toast } from '../../stores/toast.svelte';
  import { ipc, IpcUnavailableError, type SkippedFolder } from '../../ipc';

  let newFolders = $state('');
  let skippedNotes = $state<SkippedFolder[]>([]);
  let busy = $state(false);
  let picking = $state(false);
  let pickerAvailable = $state(false);
  let showLogs = $state(true);
  let logList = $state<HTMLOListElement | null>(null);

  // No `library.watchScan()` here. It hands back a per-caller timer, and
  // `SettingsView` — this page's parent, mounted for as long as this page is —
  // already holds one for the root summary. A second would poll twice and call
  // `invalidate()` twice when a scan finished.

  $effect(() => {
    ipc
      .folderPickerAvailable()
      .then((yes) => (pickerAvailable = yes))
      .catch((e) => {
        if (!(e instanceof IpcUnavailableError)) console.error('folder_picker_available failed', e);
      });
  });

  /** The textarea's lines, trimmed: one folder per line. */
  const parsedFolders = $derived(
    newFolders
      .split(/\r?\n/)
      .map((line) => line.trim())
      .filter((line) => line !== '')
  );

  /** The last segment of a folder path, for a toast that stays readable. */
  function folderLabel(target: string): string {
    const trimmed = target.replace(/[\\/]+$/, '');
    return trimmed.split(/[\\/]/).pop() || target;
  }

  function report(what: string, e: unknown) {
    if (e instanceof IpcUnavailableError) return;
    toast.error(`${what}: ${e instanceof Error ? e.message : String(e)}`);
  }

  async function addFolders(paths: string[]) {
    if (paths.length === 0 || busy || picking) return;
    busy = true;
    skippedNotes = [];
    try {
      const outcome = await settings.addFolders(paths);
      skippedNotes = outcome.skipped;
      if (outcome.added.length > 0) {
        // Keep any skipped lines in the box so the user can see what the
        // notes below refer to; clear the ones that were added.
        const added = new Set(outcome.added.map((p) => p.toLowerCase()));
        newFolders = parsedFolders.filter((p) => !added.has(p.toLowerCase())).join('\n');
      }
      // Adding folders starts a scan on the Rust side; the browse lists and
      // the artwork memo are stale from this moment.
      library.invalidate();
      if (outcome.added.length > 0) {
        const count = outcome.added.length;
        toast.success(
          tn('lib.added', count)
        );
      } else if (outcome.skipped.length > 0) {
        toast.warning(t('lib.noneAdded'));
      }
    } catch (e) {
      toast.error(
        e instanceof IpcUnavailableError
          ? t('lib.needsApp')
          : t('lib.addFailed', { reason: e instanceof Error ? e.message : String(e) })
      );
    } finally {
      busy = false;
    }
  }

  /** Browse with the shell picker, then add what was chosen. Repeated clicks
   *  add repeated folders; the backend coalesces the scans that follow. */
  async function browse() {
    if (busy || picking) return;
    picking = true;
    try {
      const start = parsedFolders.at(-1) ?? settings.folders.at(-1) ?? null;
      const chosen = await ipc.pickFolder(start);
      // The picker is dismissed, so `picking` can clear before the add —
      // `addFolders` refuses to run while a pick is in flight, and this call
      // is what the pick was for.
      picking = false;
      if (chosen !== null) await addFolders([chosen]);
    } catch (e) {
      report(t('lib.chooseFailed'), e);
    } finally {
      picking = false;
    }
  }

  async function removeFolder(path: string) {
    if (busy) return;
    busy = true;
    try {
      await settings.removeFolder(path);
      library.invalidate();
      toast.success(t('lib.removed', { path: folderLabel(path) }));
    } catch (e) {
      report(t('lib.removeFailed'), e);
    } finally {
      busy = false;
    }
  }

  async function rescan() {
    try {
      await ipc.scanLibrary();
      await library.refreshStatus();
      toast.info(t('lib.rescanning'));
    } catch (e) {
      report(t('lib.rescanFailed'), e);
    }
  }

  async function stopScan() {
    try {
      await ipc.cancelScan();
      toast.info(t('lib.stopping'));
    } catch (e) {
      report(t('lib.stopFailed'), e);
    }
  }

  /** Hours and minutes of audio, or null when the library is empty. */
  const libraryDuration = $derived.by(() => {
    const seconds = library.stats?.duration ?? 0;
    if (seconds <= 0) return null;
    const hours = Math.floor(seconds / 3600);
    const minutes = Math.round((seconds % 3600) / 60);
    return hours > 0 ? t('lib.hoursMinutes', { hours, minutes }) : `${minutes} min`;
  });

  /** One line describing the library, or what it is doing. */
  const libraryStatus = $derived.by(() => {
    const scanning = scanStatusText(library.scan);
    if (scanning) return scanning;
    if (!library.stats || library.stats.tracks === 0) return t('settings.sum.notIndexed');
    const parts = [
      tn('count.tracks', library.stats.tracks),
      tn('count.albums', library.stats.albums),
      tn('count.artists', library.stats.artists)
    ];
    if (libraryDuration) parts.push(libraryDuration);
    return parts.join(' · ');
  });

  // --- scan progress and log ---------------------------------------------
  //
  // Everything here is a rendering of `library.scan`, which the store polls
  // while a scan runs. The panel is shown only while a scan is active, or
  // when one ended early (cancelled or failed) so its log stays readable;
  // a scan that completes hides it — bar, counters and log alike — and the
  // Indexed row above carries the final counts from then on. The bar is
  // determinate only once the walk has fixed the total
  // (`scanProgressFraction`); before that it is indeterminate, because a
  // percentage over a still-growing total falls as files are found.

  const scan = $derived(library.scan);
  const fraction = $derived(scanProgressFraction(scan));
  const percent = $derived(fraction === null ? null : Math.round(fraction * 100));
  const logs = $derived(scan?.logs ?? []);
  const showScanPanel = $derived(
    scan !== null &&
      (scan.running || scan.phase === 'cancelled' || scan.phase === 'failed')
  );

  const phaseLabel = $derived.by(() => {
    switch (scan?.phase) {
      case 'walking':
        return t('lib.phase.finding');
      case 'checking':
        return t('lib.phase.checking');
      case 'reading':
        return t('lib.phase.reading');
      case 'removing':
        return t('lib.phase.removing');
      case 'done':
        return t('lib.phase.done');
      case 'cancelled':
        return t('lib.phase.cancelled');
      case 'failed':
        return t('lib.phase.failed');
      default:
        return t('lib.phase.scanning');
    }
  });

  /** The counter grid under the bar: only counts the scan actually moved. */
  const scanStats = $derived.by(() => {
    if (!scan) return [];
    const stats: [string, string][] = [
      [t('lib.of', { seen: scan.files_seen, total: scan.files_total }), t('lib.stat.checked')],
      [`${scan.dirs_seen}`, scan.dirs_seen === 1 ? t('lib.stat.folder') : t('lib.stat.folders')]
    ];
    if (scan.tracks_written > 0) stats.push([`${scan.tracks_written}`, t('lib.stat.written')]);
    if (scan.unchanged > 0) stats.push([`${scan.unchanged}`, t('lib.stat.unchanged')]);
    if (scan.tracks_removed > 0) stats.push([`${scan.tracks_removed}`, t('lib.stat.removed')]);
    if (scan.videos_skipped > 0) stats.push([`${scan.videos_skipped}`, t('lib.stat.videos')]);
    if (scan.files_skipped > 0) stats.push([`${scan.files_skipped}`, t('lib.stat.files')]);
    if (scan.dirs_skipped > 0) stats.push([`${scan.dirs_skipped}`, t('lib.stat.system')]);
    if (scan.errors > 0) stats.push([`${scan.errors}`, t('lib.stat.unreadable')]);
    return stats;
  });

  // Keep the newest log line in view while the scan runs. Jumping straight to
  // the bottom (no smooth scroll) is deliberate: lines arrive four times a
  // second, and an animated chase would never settle. Keyed on the last
  // line's sequence number, not the line count: once the backend's capped
  // log ring is full its length stops changing while lines keep arriving.
  $effect(() => {
    void logs.at(-1)?.seq;
    if (logList && showLogs) logList.scrollTop = logList.scrollHeight;
  });
</script>

<SettingsPage
  title={t('nav.library')}
  blurb={t('lib.blurb')}
>
  <SettingRow
    label={t('lib.folders')}
    description={t('lib.foldersNote')}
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
                aria-label={t('lib.removeFolder', { folder })}
              >
                <Icon name="close" size={14} />
              </button>
            </li>
          {/each}
        </ul>
        <p class="caption">
          {tn('lib.folderCount', settings.folders.length)}
        </p>
      {/if}

      <form
        class="picker"
        onsubmit={(e) => {
          e.preventDefault();
          addFolders(parsedFolders);
        }}
      >
        <Icon name="plus" size={16} />
        <textarea
          bind:value={newFolders}
          rows="3"
          placeholder={t('lib.addHint') + '\nC:\\Users\\you\\Music'}
          spellcheck="false"
          autocomplete="off"
          aria-label={t('lib.toAdd')}
        ></textarea>
        {#if pickerAvailable}
          <button
            type="button"
            class="go ghost"
            onclick={browse}
            disabled={busy || picking}
            title={t('lib.browseHint')}
          >
            {t('common.browse')}
          </button>
        {/if}
        <button
          type="submit"
          class="go"
          disabled={busy || picking || parsedFolders.length === 0}
        >
          {parsedFolders.length > 1 ? t('lib.addMany', { count: parsedFolders.length }) : t('lib.addOne')}
        </button>
      </form>

      {#each skippedNotes as skipped (skipped.path)}
        <p class="warn" role="status">{skipped.path} — {skipped.reason}.</p>
      {/each}
    </div>
  </SettingRow>

  <SettingRow label={t('lib.indexed')} description={libraryStatus}>
    {#if library.scanning}
      <button type="button" class="go" onclick={stopScan}>{t('common.stop')}</button>
    {:else}
      <button
        type="button"
        class="go"
        onclick={rescan}
        disabled={settings.folders.length === 0}
        title={settings.folders.length === 0 ? t('lib.addFirst') : t('lib.rescanNow')}
      >
        {t('lib.rescan')}
      </button>
    {/if}
  </SettingRow>

  {#if showScanPanel && scan}
    <SettingRow
      label={scan.running ? t('lib.phase.scanning') : t('lib.lastScan')}
      description={`${phaseLabel}${percent !== null ? ` — ${percent}%` : ''}`}
      stacked
    >
      <div class="scan">
        <div
          class="bar"
          role="progressbar"
          aria-label={t('lib.progress')}
          aria-valuemin="0"
          aria-valuemax="100"
          aria-valuenow={percent ?? undefined}
          aria-valuetext={percent !== null ? `${percent}%` : phaseLabel}
        >
          {#if fraction !== null}
            <div class="fill" style="transform: scaleX({fraction.toFixed(4)})"></div>
          {:else}
            <div class="fill indeterminate"></div>
          {/if}
        </div>

        <div class="scan-head">
          <span class="scan-count">
            {#if scan.phase === 'walking'}
              {tn('lib.found', scan.dirs_seen, { files: scan.files_total })}
            {:else}
              {t('lib.filesOf', { seen: Math.min(scan.files_seen, scan.files_total), total: scan.files_total })}
            {/if}
          </span>
          {#if scan.current_path}
            <span class="current" title={scan.current_path}>{scan.current_path}</span>
          {/if}
        </div>

        <dl class="stats">
          {#each scanStats as [value, label] (label)}
            <div>
              <dt>{value}</dt>
              <dd>{label}</dd>
            </div>
          {/each}
        </dl>

        <div class="log-head">
          <span>{t('lib.log')} <span class="log-count">({logs.length})</span></span>
          <button type="button" class="toggle" onclick={() => (showLogs = !showLogs)}>
            {showLogs ? t('common.hide') : t('common.show')}
          </button>
        </div>
        {#if showLogs}
          {#if logs.length > 0}
            <ol class="log" bind:this={logList} aria-label={t('lib.log')}>
              {#each logs as entry (entry.seq)}
                <li class:warn={entry.level === 'warn'} class:error={entry.level === 'error'}>
                  {entry.message}
                </li>
              {/each}
            </ol>
          {:else}
            <p class="log-empty">{t('lib.logEmpty')}</p>
          {/if}
        {/if}
      </div>
    </SettingRow>
  {/if}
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

  .caption {
    margin: 0;
    font-size: 12px;
    color: var(--text-faint);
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
    align-items: flex-start;
    gap: 9px;
    padding: 8px 6px 8px 10px;
    border: 1px solid var(--border);
    border-radius: var(--r-sm);
    background: var(--bg-base);
    color: var(--text-faint);
  }

  .picker textarea {
    flex: 1;
    min-width: 0;
    border: 0;
    background: none;
    outline: none;
    resize: vertical;
    font-family: var(--font-mono);
    font-size: 12.5px;
    line-height: 1.5;
    color: var(--text);
  }

  .picker textarea::placeholder {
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

  .go.ghost {
    background: var(--bg-hover);
  }

  .go:active:not(:disabled) {
    scale: var(--press-scale);
  }

  .go:disabled,
  .remove:disabled,
  .toggle:disabled {
    opacity: 0.45;
    cursor: default;
  }

  .warn {
    margin: 0;
    font-size: 12px;
    color: var(--warning);
  }

  /* --- running scan: bar, counters, log -------------------------------- */

  .scan {
    display: flex;
    flex-direction: column;
    gap: 10px;
    width: 100%;
  }

  .bar {
    position: relative;
    height: 8px;
    border-radius: var(--r-full);
    background: var(--bg-base);
    border: 1px solid var(--border);
    overflow: hidden;
  }

  /* Width is a transform, never the `width` property: scaleX rides the
     compositor in WebView2, animating width does not. The fill is its own
     element at full width, scaled down to the fraction. */
  .fill {
    position: absolute;
    inset: 0;
    border-radius: inherit;
    background: var(--accent-gradient);
    transform-origin: left center;
    transition: transform var(--t-med) var(--ease-out);
  }

  .fill.indeterminate {
    inset: 0 auto 0 0;
    width: 38%;
    transition: none;
    animation: scan-sweep calc(var(--t-slow) * 4) var(--ease-in-out) infinite alternate;
  }

  @keyframes scan-sweep {
    from {
      transform: translateX(0);
    }
    to {
      transform: translateX(163%);
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .fill {
      transition: none;
    }
    .fill.indeterminate {
      animation: none;
      width: 100%;
      opacity: 0.5;
    }
  }

  .scan-head {
    display: flex;
    align-items: baseline;
    gap: 12px;
    min-width: 0;
    font-size: 12.5px;
  }

  .scan-count {
    flex: none;
    color: var(--text);
    font-weight: 500;
  }

  .current {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-family: var(--font-mono);
    font-size: 11.5px;
    color: var(--text-faint);
  }

  .stats {
    display: flex;
    flex-wrap: wrap;
    gap: 8px 20px;
    margin: 0;
  }

  .stats div {
    display: flex;
    flex-direction: column;
  }

  .stats dt {
    font-size: 13px;
    font-weight: 600;
    color: var(--text);
  }

  .stats dd {
    margin: 0;
    font-size: 11px;
    color: var(--text-faint);
  }

  .log-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    font-size: 12.5px;
    font-weight: 500;
    color: var(--text);
  }

  .log-count {
    color: var(--text-faint);
    font-weight: 400;
  }

  .toggle {
    padding: 2px 8px;
    border-radius: var(--r-sm);
    font-size: 12px;
    color: var(--text-muted);
    transition:
      background var(--t-fast) var(--ease-out),
      color var(--t-fast) var(--ease-out);
  }

  .toggle:hover {
    background: var(--bg-hover);
    color: var(--text);
  }

  .log {
    margin: 0;
    padding: 10px 12px 10px 28px;
    max-height: 220px;
    overflow-y: auto;
    border: 1px solid var(--border);
    border-radius: var(--r-sm);
    background: var(--bg-base);
    font-family: var(--font-mono);
    font-size: 11.5px;
    line-height: 1.65;
    color: var(--text-muted);
  }

  .log li.warn {
    color: var(--warning);
  }

  .log li.error {
    color: var(--danger);
  }

  .log-empty {
    margin: 0;
    font-size: 12px;
    color: var(--text-faint);
  }
</style>
