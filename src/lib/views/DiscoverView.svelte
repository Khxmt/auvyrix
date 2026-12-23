<script lang="ts">
  /** Discover: browse and search open catalogues and play what is found.
   *
   *  Three screens in one: the home page, the results and an open album. What is played goes in
   *  the ordinary queue, so the player around this page has nothing to learn
   *  about streaming. */

  import { t, tn } from '../i18n/index.svelte';
  import { onMount } from 'svelte';
  import Icon from '../icons/Icon.svelte';
  import Artwork from '../Artwork.svelte';
  import Menu, { type MenuItem } from '../Menu.svelte';
  import StreamArt from '../StreamArt.svelte';
  import DiscoverHome from './DiscoverHome.svelte';
  import VirtualList from '../VirtualList.svelte';
  import SegmentedControl from '../settings/SegmentedControl.svelte';
  import { ipc, IpcUnavailableError } from '../ipc';
  import type { ConvertId, SourceId, StreamItem, StreamTrack } from '../ipc';
  import { formatSize } from '../bytes';
  import { SOURCES } from '../sources';
  import { discover } from '../stores/discover.svelte';
  import { downloads } from '../stores/downloads.svelte';
  import { jamendo } from '../stores/jamendo.svelte';
  import { player, formatTime } from '../stores/player.svelte';
  import { playlist } from '../stores/playlist.svelte';
  import { settings } from '../stores/settings.svelte';
  import { toast } from '../stores/toast.svelte';
  import { ui } from '../stores/ui.svelte';

  const RESULT_HEIGHT = 58;
  const TRACK_HEIGHT = 44;

  const sources = (['archive', 'jamendo'] satisfies SourceId[]).map((value) => ({
    value,
    label: SOURCES[value].label
  }));

  onMount(() => void jamendo.refresh());

  let firstVisible = $state(0);

  // Ask for the next page while there is still a screen or two to scroll.
  $effect(() => {
    if (discover.results.length > 0 && firstVisible + 30 > discover.results.length) {
      void discover.more();
    }
  });

  const album = $derived(discover.album);
  const searching = $derived(discover.query.trim() !== '');

  const details = $derived.by(() => {
    const r = album?.recording;
    if (!r) return [];
    return [
      { label: t('recording.source'), value: r.source },
      { label: t('recording.lineage'), value: r.lineage },
      { label: t('recording.taper'), value: r.taper },
      { label: t('recording.transferer'), value: r.transferer }
    ].filter((row) => row.value !== null);
  });

  /** `CC BY-NC 3.0` out of a licence address, or null when there is none. */
  const license = $derived.by(() => {
    const url = album?.license_url;
    if (!url) return null;
    const [, kind, version] = /\/(?:licenses|publicdomain)\/([a-z-]+)(?:\/([\d.]+))?/.exec(url) ?? [];
    if (!kind) return 'Creative Commons';
    if (kind === 'publicdomain' || kind === 'mark') return t('license.publicDomain');
    if (kind === 'zero') return 'CC0';
    return ['CC', kind.toUpperCase(), version].filter(Boolean).join(' ');
  });

  /** The formats this album will play as, usually one. */
  const formats = $derived([...new Set(album?.tracks.map((track) => track.format) ?? [])].join(', '));

  /** Tracks of the open album that are in the list of downloads and not saved
   *  yet, and how many are saved. */
  const rows = $derived(downloads.list.filter((row) => row.album_key === album?.key));
  const saving = $derived(rows.filter((row) => row.state !== 'done' && row.state !== 'failed').length);
  const doneRows = $derived(rows.filter((row) => row.state === 'done').length);
  const saved = $derived(album?.tracks.filter((track) => track.saved).length ?? 0);
  const allSaved = $derived(album !== null && saved === album.tracks.length);
  /** Nothing is left to ask for. Counted, because what is being saved may be
   *  another file of the track than the one that plays. */
  const underWay = $derived(!allSaved && saved + saving >= (album?.tracks.length ?? 0));

  // A track that has just been saved plays from its file from now on. The rows
  // are counted and not the event, which comes four times a second.
  let seen: { key: string | undefined; done: number } = { key: undefined, done: 0 };
  $effect(() => {
    const now = { key: album?.key, done: doneRows };
    if (now.key === seen.key && now.done > seen.done) void discover.refreshSaved();
    seen = now;
  });

  let saveButton = $state<HTMLButtonElement | null>(null);
  let choosing = $state(false);

  /** A format of the menu. An MP3 the source has and one made here differ. */
  const choiceOf = (format: { id: string; convert: ConvertId | null }) =>
    format.convert ? `convert:${format.convert}` : format.id;

  /** What the settings ask to convert to, when this album and this machine can. */
  const preferred = $derived(
    album?.formats.find(
      (format) => format.convert !== null && format.convert === settings.streamingSaveFormat
    ) ?? null
  );

  const choices = $derived<MenuItem<string>[]>(
    (album?.formats ?? []).map((format) => ({
      value: choiceOf(format),
      label: [
        format.track_count < (album?.tracks.length ?? 0)
          ? t('discover.formatFor', { format: format.label, count: format.track_count, total: album?.tracks.length ?? 0 })
          : format.label,
        format.convert ? t('discover.converted', { size: formatSize(format.size_bytes) }) : formatSize(format.size_bytes),
        format.is_played ? t('discover.playingThese') : null
      ]
        .filter(Boolean)
        .join(' · ')
    }))
  );

  function save(choice: string | null) {
    choosing = false;
    if (!album) return;
    const chosen = album.formats.find((format) => choiceOf(format) === choice);
    const convert = chosen?.convert ?? null;
    const format = convert ? null : (chosen?.id ?? null);
    void downloads.start(album, null, { format, convert }, discover.artworkId);
  }

  function onSave() {
    if (underWay) ui.go('downloads');
    else if (choices.length > 1) choosing = !choosing;
    else save(choices[0]?.value ?? null);
  }

  function saveTrack(track: StreamTrack) {
    if (!album) return;
    const convert = preferred?.convert ?? null;
    const format = convert ? null : track.format.toLowerCase();
    void downloads.start(album, [track.key], { format, convert }, discover.artworkId);
  }

  /** Whether a track can be saved, is on its way, or is here. */
  function savedState(track: StreamTrack): 'saved' | 'saving' | 'open' {
    if (track.saved) return 'saved';
    const state = downloads.byKey.get(track.key)?.state;
    return state === undefined || state === 'failed' || state === 'done' ? 'open' : 'saving';
  }

  function subtitle(item: { artist: string; date: string }): string {
    return [item.artist, item.date].filter(Boolean).join(' · ');
  }

  function playTrack(index: number, track: StreamTrack) {
    if (playlist.current?.path === track.key && player.track?.path === track.key) player.toggle();
    else void discover.play(index);
  }

  function enqueue() {
    void discover.enqueue();
    toast.info(t('discover.queued', { title: album?.title ?? '' }));
  }

  function openPage(key: string) {
    ipc.streamOpenPage(key).catch((e) => {
      if (!(e instanceof IpcUnavailableError)) toast.error(t('common.browserFailed'));
    });
  }

  function openJamendoSettings() {
    ui.go('settings');
    ui.openSettingsPage('streaming');
  }

  function onSubmit(event: SubmitEvent) {
    event.preventDefault();
    void discover.search();
  }
</script>

{#if discover.opened}
  {@const opened = discover.opened}
  <div class="screen">
    <button class="back" onclick={() => discover.close()}>
      <Icon name="chevronLeft" size={16} />
      {searching ? t('discover.results') : t('nav.discover')}
    </button>

    <header class="album">
      <Artwork artworkId={discover.artworkId} size={132} />
      <div class="about">
        <h1>{album?.title ?? opened.title}</h1>
        <p class="muted">{subtitle(album ?? opened)}</p>
        {#if album}
          <p class="faint">
            {[
              tn('count.tracks', album.tracks.length),
              formats,
              license ??
                (album.source === 'jamendo' ? t('license.several') : t('license.none')),
              album.source === 'jamendo' ? t('discover.jamendoStreamOnly') : null,
              album.source === 'archive' && album.stream_only ? t('discover.streamOnly') : null
            ]
              .filter(Boolean)
              .join(' · ')}
          </p>
          <div class="actions">
            <button class="act primary" onclick={() => discover.play()}>
              <Icon name="play" size={14} />
              {t('common.play')}
            </button>
            <button class="act" onclick={enqueue}>{t('queue.add')}</button>
            {#if album.formats.length > 0}
              <button
                class="act"
                bind:this={saveButton}
                disabled={allSaved}
                aria-haspopup={choices.length > 1 && !underWay ? 'menu' : undefined}
                aria-expanded={choices.length > 1 && !underWay ? choosing : undefined}
                onclick={onSave}
              >
                <Icon name={allSaved ? 'check' : 'download'} size={14} />
                {allSaved ? t('common.saved') : underWay ? t('discover.savingCount', { count: saving }) : t('common.save')}
              </button>
              {#if choosing}
                <Menu
                  anchor={saveButton}
                  items={choices}
                  value={preferred ? choiceOf(preferred) : ''}
                  label={t('discover.saveAlbumAs')}
                  onChoose={save}
                  onClose={() => (choosing = false)}
                />
              {/if}
            {/if}
            <button class="act" onclick={() => openPage(opened.key)} title={album.page_url}>
              {t(SOURCES[album.source].open)}
            </button>
          </div>
        {/if}
      </div>
    </header>

    {#if discover.albumError}
      <div class="empty" role="alert">
        <p>{discover.albumError}</p>
        <button class="act" onclick={() => discover.open(opened)}>{t('common.tryAgain')}</button>
      </div>
    {:else if !album}
      <div class="empty" role="status"><p>{t('common.loading')}</p></div>
    {:else}
      {#if album.recording}
        <details class="recording">
          <summary>{t('discover.details')}</summary>
          {#if details.length > 0}
            <dl>
              {#each details as row (row.label)}
                <dt>{row.label}</dt>
                <dd>{row.value}</dd>
              {/each}
            </dl>
          {:else}
            <p>{t('discover.noDetails')}</p>
          {/if}
        </details>
      {/if}

      <div class="list">
        <VirtualList
          items={album.tracks}
          rowHeight={TRACK_HEIGHT}
          label={t('track.list')}
          key={(track: StreamTrack) => track.key}
        >
          {#snippet row(track: StreamTrack, index: number)}
            {@const current = player.track?.path === track.key}
            <div class="track">
              <button class="row" class:current onclick={() => playTrack(index, track)}>
                <span class="num">
                  {#if current}
                    <Icon name={player.isPlaying ? 'pause' : 'play'} size={14} />
                  {:else}
                    {index + 1}
                  {/if}
                </span>
                <Artwork artworkId={discover.artworkId} size={32} radius="var(--r-xs)" />
                <span class="main">
                  <span class="title truncate">{track.title}</span>
                  {#if track.artist && track.artist !== album.artist}
                    <span class="sub truncate">{track.artist}</span>
                  {/if}
                </span>
                <span class="side">{track.format}</span>
                <span class="time">{track.duration > 0 ? formatTime(track.duration) : ''}</span>
              </button>
              {#if album.formats.length > 0}
                {@const state = savedState(track)}
                {#if state === 'open'}
                  <button
                    class="keep"
                    aria-label={t('discover.saveTrack', { title: track.title })}
                    title={preferred ? t('discover.saveAs', { format: preferred.label }) : t('discover.saveThis', { format: track.format })}
                    onclick={() => saveTrack(track)}
                  >
                    <Icon name="download" size={15} />
                  </button>
                {:else}
                  <span
                    class="keep"
                    class:done={state === 'saved'}
                    role="img"
                    aria-label={state === 'saved' ? t('common.saved') : t('discover.beingSaved')}
                    title={state === 'saved' ? t('discover.savedHere') : t('discover.beingSaved')}
                  >
                    {#if state === 'saved'}<Icon name="check" size={15} />{:else}…{/if}
                  </span>
                {/if}
              {/if}
            </div>
          {/snippet}
        </VirtualList>
      </div>
    {/if}
  </div>
{:else}
  <div class="screen">
    <div class="find">
      <form class="search" role="search" onsubmit={onSubmit}>
        <Icon name="search" size={16} />
        <input
          type="search"
          data-search
          placeholder={t('discover.searchBy', { source: t(SOURCES[discover.source].name), fields: t(SOURCES[discover.source].searchesBy) })}
          aria-label={t('discover.searchIn', { source: t(SOURCES[discover.source].name) })}
          maxlength="200"
          spellcheck="false"
          value={discover.query}
          oninput={(e) => discover.setQuery(e.currentTarget.value)}
        />
      </form>
      {#if jamendo.hasId}
        <SegmentedControl
          label={t('discover.where')}
          value={discover.source}
          options={sources}
          onChange={(source) => discover.setSource(source)}
        />
      {/if}
    </div>

    {#if !searching}
      <DiscoverHome />
    {:else}
      <button class="back" onclick={() => discover.setQuery('')}>
        <Icon name="chevronLeft" size={16} />
        {t('nav.discover')}
      </button>
      <p class="status faint" role="status">
        {#if discover.searching && discover.results.length === 0}
          {t('common.searching')}
        {:else if discover.answered && !discover.error}
          {#if discover.total === null}
            {t('discover.resultsFrom', { source: t(SOURCES[discover.source].name) })}
          {:else}
            {tn('count.results', discover.total)}
          {/if}
        {/if}
      </p>

      {#if discover.error}
        <div class="notice" role="alert">
          <span>{discover.error}</span>
          <span class="choices">
            {#if discover.source === 'jamendo'}
              <button class="act" onclick={openJamendoSettings}>{t('discover.jamendoSettings')}</button>
            {/if}
            <button class="act" onclick={() => discover.search()}>{t('common.tryAgain')}</button>
          </span>
        </div>
      {/if}

      {#if discover.results.length > 0}
        <div class="list" class:stale={discover.searching && discover.query.trim() !== discover.answered}>
          <VirtualList
            items={discover.results}
            rowHeight={RESULT_HEIGHT}
            label={t('common.searchResults')}
            key={(item: StreamItem) => item.key}
            bind:firstVisible
          >
            {#snippet row(item: StreamItem)}
              <button class="row" onclick={() => discover.open(item)}>
                <StreamArt
                  itemKey={item.key}
                  fallbackKey={item.artist_key}
                  size={42}
                  radius="var(--r-xs)"
                />
                <span class="main">
                  <span class="title truncate">{item.title}</span>
                  <span class="sub truncate">
                    {[subtitle(item), item.source].filter(Boolean).join(' · ')}
                  </span>
                </span>
                {#if item.saved}<span class="side">{t('common.saved')}</span>{/if}
                <Icon name="chevronRight" size={15} />
              </button>
            {/snippet}
          </VirtualList>
        </div>
      {:else if discover.answered && !discover.error && !discover.searching}
        <div class="empty">
          <Icon name="discover" size={34} weight={1.4} />
          <p>{t('discover.nothingFound', { query: discover.answered })}</p>
        </div>
      {/if}
    {/if}
  </div>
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

  h1 {
    font-family: var(--font-display);
    font-size: 22px;
    overflow-wrap: anywhere;
  }

  p {
    margin: 0;
  }

  .muted {
    margin-top: 2px;
    font-size: 12.5px;
    color: var(--text-muted);
  }

  .faint {
    font-size: 12px;
    color: var(--text-faint);
  }

  .status {
    min-height: 16px;
  }

  .find {
    flex: none;
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px 12px;
  }

  .choices {
    flex: none;
    display: flex;
    gap: 8px;
  }

  .search {
    flex: 0 1 520px;
    display: flex;
    align-items: center;
    gap: 9px;
    min-width: 220px;
    height: calc(var(--ctl-size) + 8px);
    padding-inline: 12px;
    border: 1px solid var(--border);
    border-radius: var(--r-md);
    background: var(--bg-surface);
    color: var(--text-muted);
  }

  .search:focus-within {
    border-color: var(--accent);
  }

  .search input {
    flex: 1;
    min-width: 0;
    height: 100%;
    border: 0;
    outline: none;
    background: none;
    color: var(--text);
    font-size: 13px;
  }

  .notice {
    flex: none;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 9px 12px;
    border-radius: var(--r-sm);
    background: color-mix(in oklab, var(--danger) 14%, transparent);
    color: var(--danger);
    font-size: 12.5px;
  }

  .back {
    flex: none;
    align-self: flex-start;
    display: inline-flex;
    align-items: center;
    gap: 4px;
    font-size: 12.5px;
    color: var(--text-muted);
  }

  .back:hover {
    color: var(--text);
  }

  .album {
    flex: none;
    display: flex;
    gap: 18px;
  }

  .about {
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 5px;
  }

  .about h1 {
    display: -webkit-box;
    -webkit-box-orient: vertical;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    overflow: hidden;
  }

  .actions {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    margin-top: 5px;
  }

  .act {
    flex: none;
    display: inline-flex;
    align-items: center;
    gap: 7px;
    height: calc(var(--ctl-size) + 4px);
    padding-inline: 12px;
    border: 1px solid var(--border);
    border-radius: var(--r-md);
    background: var(--bg-surface);
    color: var(--text);
    font-size: 12.5px;
    transition: background var(--t-fast) var(--ease-out);
  }

  .act:hover {
    background: var(--bg-hover);
  }

  .act:disabled {
    background: none;
    color: var(--text-muted);
  }

  .act.primary {
    border-color: transparent;
    background: var(--accent);
    color: var(--on-accent);
    font-weight: 600;
  }

  .recording {
    flex: none;
    font-size: 12.5px;
    color: var(--text-muted);
  }

  .recording summary {
    cursor: pointer;
  }

  .recording dl,
  .recording p {
    max-height: 180px;
    margin: 8px 0 0;
    overflow: auto;
  }

  .recording dl {
    display: grid;
    grid-template-columns: max-content 1fr;
    gap: 5px 16px;
    user-select: text;
  }

  dt {
    color: var(--text-faint);
  }

  dd {
    margin: 0;
    overflow-wrap: anywhere;
    color: var(--text);
  }

  /* A flex column, because that is what bounds the list inside it. Without
     one the list is as tall as all its rows, and every row is drawn. */
  .list {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    transition: opacity var(--t-fast) var(--ease-out);
  }

  .list.stale {
    opacity: 0.5;
  }

  .row {
    width: 100%;
    height: 100%;
    display: flex;
    align-items: center;
    gap: 12px;
    padding-inline: 10px;
    border-radius: var(--r-sm);
    text-align: left;
    color: var(--text-muted);
    transition: background var(--t-fast) var(--ease-out);
  }

  .row:hover {
    background: var(--bg-hover);
    color: var(--text);
  }

  .track {
    height: 100%;
    display: flex;
    align-items: center;
    gap: 4px;
  }

  .track .row {
    flex: 1;
    min-width: 0;
  }

  .keep {
    flex: none;
    display: grid;
    place-items: center;
    width: 32px;
    height: 32px;
    border-radius: var(--r-sm);
    color: var(--text-faint);
    transition: background var(--t-fast) var(--ease-out);
  }

  button.keep:hover {
    background: var(--bg-hover);
    color: var(--text);
  }

  .keep.done {
    color: var(--accent);
  }

  .row.current {
    background: var(--bg-selected);
    color: var(--accent);
  }

  .num {
    flex: none;
    width: 30px;
    text-align: right;
    font-size: 11.5px;
    font-variant-numeric: tabular-nums;
    color: var(--text-faint);
  }

  .row.current .num {
    color: inherit;
  }

  .main {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .title {
    font-size: 13.5px;
    font-weight: 500;
  }

  .sub,
  .side,
  .time {
    font-size: 11.5px;
    color: var(--text-faint);
  }

  .side,
  .time {
    flex: none;
    font-variant-numeric: tabular-nums;
  }

  .time {
    width: 52px;
    text-align: right;
  }

  .empty {
    flex: 1;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 12px;
    font-size: 13px;
    text-align: center;
    color: var(--text-faint);
  }
</style>
