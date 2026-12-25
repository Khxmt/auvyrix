<script lang="ts">
  /** Streaming: which of its pages the sidebar shows, and how a stream plays.
   *
   *  Discover works. Radio, Podcasts and Servers are placeholder screens for
   *  later stages of phase 7, so their switches govern visibility only and
   *  are Hide by default: the sidebar offers only screens that work. */

  import { formatSize } from '../../bytes';
  import { t } from '../../i18n/index.svelte';
  import SettingsPage from '../../settings/SettingsPage.svelte';
  import SettingRow from '../../settings/SettingRow.svelte';
  import SegmentedControl from '../../settings/SegmentedControl.svelte';
  import {
    ipc,
    IpcUnavailableError,
    type ConvertId,
    type SaveFormatId,
    type StreamPreferId
  } from '../../ipc';
  import { discover } from '../../stores/discover.svelte';
  import { jamendo } from '../../stores/jamendo.svelte';
  import { settings } from '../../stores/settings.svelte';
  import { toast } from '../../stores/toast.svelte';

  const showHide = $derived([
    { value: 'show', label: t('common.show') },
    { value: 'hide', label: t('common.hide') }
  ]);

  const prefer: { value: StreamPreferId; label: string }[] = $derived([
    { value: 'original', label: t('stream.original') },
    { value: 'smaller', label: t('stream.smaller') }
  ]);

  const converted: { value: ConvertId; label: string }[] = $derived([
    { value: 'alac', label: t('stream.alac') },
    { value: 'aac', label: 'M4A' },
    { value: 'mp3', label: 'MP3' }
  ]);

  /** What Windows has encoders for, and what is chosen even if it has not. */
  let conversions = $state<ConvertId[]>([]);
  const saveFormats = $derived<{ value: SaveFormatId; label: string }[]>([
    { value: 'original', label: t('stream.original') },
    ...converted.filter(
      ({ value }) => conversions.includes(value) || value === settings.streamingSaveFormat
    )
  ]);

  $effect(() => {
    ipc
      .streamConversions()
      .then((found) => (conversions = found))
      .catch((e) => fail(t('stream.encodersFailed'), e));
  });

  /** What is being typed. Emptied as soon as it has been handed over. */
  let jamendoId = $state('');
  let checking = $state(false);
  /** Why the last ID that was entered is not in use. */
  let refused = $state<string | null>(null);

  $effect(() => {
    void jamendo.refresh();
  });

  async function setJamendoId(id: string | null) {
    if (checking) return;
    checking = true;
    refused = null;
    try {
      await jamendo.setId(id);
      jamendoId = '';
      if (!jamendo.hasId) discover.leaveJamendo();
    } catch (e) {
      if (e instanceof IpcUnavailableError) refused = t('stream.needsApp');
      else refused = typeof e === 'string' ? e : t('stream.idFailed');
    } finally {
      checking = false;
    }
  }

  function onJamendoSubmit(event: SubmitEvent) {
    event.preventDefault();
    if (jamendoId.trim() !== '') void setJamendoId(jamendoId);
  }

  let folder = $state<string | null>(null);
  let picking = $state(false);

  function fail(what: string, e: unknown) {
    if (!(e instanceof IpcUnavailableError)) toast.error(typeof e === 'string' ? e : what);
  }

  async function readFolder() {
    folder = await ipc.downloadFolderPath().catch(() => null);
  }

  $effect(() => {
    void readFolder();
  });

  async function setFolder(path: string) {
    await settings.setStreamingDownloadFolder(path);
    await readFolder();
  }

  async function chooseFolder() {
    if (picking) return;
    picking = true;
    try {
      const chosen = await ipc.pickFolder(folder);
      if (chosen !== null) await setFolder(chosen);
    } catch (e) {
      fail(t('stream.chooseFailed'), e);
    } finally {
      picking = false;
    }
  }

  /** The sizes on offer, and whatever a hand-edited file asks for. */
  const cacheSizes = $derived(
    [...new Set([512, 2048, 5120, 10240, settings.streamingCacheMb])]
      .sort((a, b) => a - b)
      .map((mb) => ({ value: mb, label: mb < 1024 ? `${mb} MB` : `${+(mb / 1024).toFixed(1)} GB` }))
  );

  /** Bytes in the stream cache, or null until that is known. */
  let cacheUsed = $state<number | null>(null);
  let clearing = $state(false);

  async function readCacheUsed() {
    cacheUsed = await ipc.streamCacheSize().catch(() => null);
  }

  $effect(() => {
    void readCacheUsed();
  });

  async function setCacheLimit(mb: number) {
    await settings.setStreamingCacheMb(mb);
    await readCacheUsed();
  }

  async function clearCache() {
    if (clearing) return;
    clearing = true;
    try {
      cacheUsed = await ipc.streamCacheClear();
      if (cacheUsed > 0) toast.info(t('stream.cacheKept'));
    } catch (e) {
      fail(t('stream.cacheClearFailed'), e);
    } finally {
      clearing = false;
    }
  }
</script>

<SettingsPage
  title={t('nav.streaming')}
  blurb={t('stream.blurb')}
>
  <SettingRow
    label={t('nav.discover')}
    description={t('stream.discoverNote')}
  >
    <SegmentedControl
      label={t('stream.showDiscover')}
      value={settings.streamingShowDiscover ? 'show' : 'hide'}
      options={showHide}
      onChange={(v) => settings.setStreamingShowDiscover(v === 'show')}
    />
  </SettingRow>

  <SettingRow
    label="Jamendo"
    description={t('stream.jamendoNote')}
    stacked
  >
    <div class="jamendo">
      <form class="folder" onsubmit={onJamendoSubmit}>
        <input
          type="password"
          autocomplete="off"
          spellcheck="false"
          maxlength="100"
          placeholder={jamendo.hasId ? t('stream.replaceId') : t('stream.clientId')}
          aria-label={t('stream.jamendoId')}
          aria-describedby="jamendo-status"
          aria-invalid={refused !== null}
          bind:value={jamendoId}
        />
        <button type="submit" disabled={checking || jamendoId.trim() === ''}>
          {checking ? t('common.checking') : t('common.save')}
        </button>
        {#if jamendo.hasId}
          <button type="button" disabled={checking} onclick={() => setJamendoId(null)}>
            {t('common.remove')}
          </button>
        {/if}
        <button
          type="button"
          onclick={() =>
            ipc.jamendoOpenPortal().catch((e) => fail(t('common.browserFailed'), e))}
        >
          {t('stream.getId')}
        </button>
      </form>
      <p id="jamendo-status" class:bad={(refused ?? jamendo.problem) !== null} role="status">
        {refused ??
          jamendo.problem ??
          (jamendo.hasId ? t('stream.idSaved') : t('stream.idNone'))}
      </p>
    </div>
  </SettingRow>

  <SettingRow
    label={t('stream.file')}
    description={t('stream.fileNote')}
  >
    <SegmentedControl
      label={t('stream.file')}
      value={settings.streamingPrefer}
      options={prefer}
      onChange={(v) => settings.setStreamingPrefer(v)}
    />
  </SettingRow>

  <SettingRow
    label={t('stream.folder')}
    description={t('stream.folderNote')}
  >
    <div class="folder">
      <span class="path truncate" title={folder}>{folder ?? t('stream.noFolder')}</span>
      <button onclick={chooseFolder} disabled={picking}>{t('common.change')}</button>
      {#if settings.streamingDownloadFolder !== ''}
        <button onclick={() => setFolder('')}>{t('common.reset')}</button>
      {/if}
    </div>
  </SettingRow>

  <SettingRow
    label={t('stream.saveAs')}
    description={t('stream.saveAsNote')}
  >
    <SegmentedControl
      label={t('stream.saveAs')}
      value={settings.streamingSaveFormat}
      options={saveFormats}
      onChange={(v) => settings.setStreamingSaveFormat(v)}
    />
  </SettingRow>

  <SettingRow
    label={t('stream.cache')}
    description={t('stream.cacheNote')}
  >
    <div class="folder cache">
      {#if cacheUsed !== null}
        <span class="used">
          {cacheUsed > 0
            ? t('stream.cacheUsed', { size: formatSize(cacheUsed) })
            : t('stream.cacheEmpty')}
        </span>
      {/if}
      <button
        aria-label={t('stream.cacheClear')}
        disabled={clearing || !cacheUsed}
        onclick={clearCache}
      >
        {t('common.clear')}
      </button>
      <SegmentedControl
        label={t('stream.cacheSize')}
        value={settings.streamingCacheMb}
        options={cacheSizes}
        onChange={setCacheLimit}
      />
    </div>
  </SettingRow>

  <SettingRow
    label={t('nav.radio')}
    description={t('stream.radioNote')}
  >
    <SegmentedControl
      label={t('stream.showRadio')}
      value={settings.streamingShowRadio ? 'show' : 'hide'}
      options={showHide}
      onChange={(v) => settings.setStreamingShowRadio(v === 'show')}
    />
  </SettingRow>

  <SettingRow
    label={t('nav.podcasts')}
    description={t('stream.podcastsNote')}
  >
    <SegmentedControl
      label={t('stream.showPodcasts')}
      value={settings.streamingShowPodcasts ? 'show' : 'hide'}
      options={showHide}
      onChange={(v) => settings.setStreamingShowPodcasts(v === 'show')}
    />
  </SettingRow>

  <SettingRow
    label={t('nav.servers')}
    description={t('stream.serversNote')}
  >
    <SegmentedControl
      label={t('stream.showServers')}
      value={settings.streamingShowServers ? 'show' : 'hide'}
      options={showHide}
      onChange={(v) => settings.setStreamingShowServers(v === 'show')}
    />
  </SettingRow>
</SettingsPage>

<style>
  .folder {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
  }

  .path {
    min-width: 0;
    max-width: 300px;
    font-size: 12.5px;
    color: var(--text-muted);
    user-select: text;
  }

  .cache {
    flex-wrap: wrap;
    justify-content: flex-end;
  }

  .used {
    font-size: 12.5px;
    color: var(--text-muted);
    font-variant-numeric: tabular-nums;
  }

  .jamendo {
    display: flex;
    flex-direction: column;
    gap: 7px;
    min-width: 0;
  }

  .jamendo .folder {
    flex-wrap: wrap;
  }

  .jamendo p {
    margin: 0;
    font-size: 12px;
    color: var(--text-muted);
  }

  .jamendo p.bad {
    color: var(--danger);
  }

  input {
    flex: 0 1 240px;
    min-width: 140px;
    height: calc(var(--ctl-size) + 4px);
    padding-inline: 10px;
    border: 1px solid var(--border);
    border-radius: var(--r-md);
    background: var(--bg-surface);
    color: var(--text);
    font-size: 12.5px;
  }

  input:focus-visible {
    border-color: var(--accent);
    outline: none;
  }

  button:disabled {
    color: var(--text-faint);
  }

  button {
    flex: none;
    height: calc(var(--ctl-size) + 4px);
    padding-inline: 12px;
    border: 1px solid var(--border);
    border-radius: var(--r-md);
    background: var(--bg-surface);
    font-size: 12.5px;
    transition: background var(--t-fast) var(--ease-out);
  }

  button:hover {
    background: var(--bg-hover);
  }
</style>
