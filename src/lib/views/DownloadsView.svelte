<script lang="ts">
  /** Downloads: what is being saved from a stream, and what was.
   *
   *  The list and all of the work are Rust's. Clearing a row that is done
   *  leaves its file, which is an ordinary track of the library by then. */

  import { t } from '../i18n/index.svelte';
  import Icon from '../icons/Icon.svelte';
  import Artwork from '../Artwork.svelte';
  import VirtualList from '../VirtualList.svelte';
  import type { Download } from '../ipc';
  import { formatSize } from '../bytes';
  import { downloads } from '../stores/downloads.svelte';
  import { playlist } from '../stores/playlist.svelte';

  const ROW_HEIGHT = 62;

  const unfinished = $derived(downloads.list.filter((row) => row.state !== 'done'));
  const done = $derived(downloads.list.filter((row) => row.state === 'done'));
  /** Work first, in its order, and then what is done, newest first. */
  const rows = $derived([...unfinished, ...[...done].reverse()]);

  const active = $derived(downloads.state.unfinished > 0);
  const stopped = $derived(
    downloads.list.some((row) => row.state === 'paused' || row.state === 'failed')
  );

  const summary = $derived(
    [
      unfinished.length > 0 ? t('downloads.toGo', { count: unfinished.length }) : null,
      done.length > 0 ? t('downloads.savedCount', { count: done.length }) : null
    ]
      .filter(Boolean)
      .join(' · ')
  );

  /** 0 to 1 of a row, or null when the source did not say how long it is. */
  function share(row: Download): number | null {
    if (row.state === 'finishing') return 1;
    if (row.size_bytes === 0) return null;
    return Math.min(1, (downloads.progress.get(row.id) ?? 0) / row.size_bytes);
  }

  function status(row: Download): string {
    const size = formatSize(row.size_bytes);
    switch (row.state) {
      case 'fetching': {
        const here = formatSize(downloads.progress.get(row.id) ?? 0);
        const done = here || '0 MB';
        return size ? t('downloads.of', { done, size }) : done;
      }
      case 'finishing':
        return row.convert ? t('downloads.converting') : t('downloads.checking');
      case 'waiting':
        return t('downloads.waiting');
      case 'paused':
        return row.reason ?? t('downloads.paused');
      case 'failed':
        return row.reason ?? t('downloads.failed');
      case 'done':
        return row.reason ?? size;
    }
  }

  function play(row: Download) {
    if (row.path === null) return;
    playlist.playList(t('nav.downloads'), [
      {
        path: row.path,
        title: row.title,
        subtitle: row.artist,
        artwork_id: row.artwork_id,
        duration: 0
      }
    ]);
  }
</script>

<div class="screen">
  <header>
    <div>
      <h1>{t('nav.downloads')}</h1>
      <p class="faint" role="status">{summary}</p>
    </div>
    <div class="actions">
      {#if active}
        <button class="act" onclick={() => downloads.pause(null)}>{t('downloads.pauseAll')}</button>
      {/if}
      {#if stopped}
        <button class="act" onclick={() => downloads.resume(null)}>{t('downloads.resumeAll')}</button>
      {/if}
      {#if done.length > 0}
        <button class="act" onclick={() => downloads.clearDone()}>{t('downloads.clearFinished')}</button>
      {/if}
      <button class="act" onclick={() => downloads.openFolder()}>{t('downloads.openFolder')}</button>
    </div>
  </header>

  {#if downloads.state.held}
    <div class="notice" role="status">
      <span>{t('downloads.held', { reason: downloads.state.held })}</span>
      <button class="act" onclick={() => downloads.resume([])}>{t('downloads.tryNow')}</button>
    </div>
  {/if}

  {#if rows.length === 0}
    <div class="empty">
      <Icon name="download" size={34} weight={1.4} />
      <p>{t('downloads.empty')}</p>
    </div>
  {:else}
    <div class="list">
      <VirtualList
        items={rows}
        rowHeight={ROW_HEIGHT}
        label={t('nav.downloads')}
        key={(row: Download) => String(row.id)}
      >
        {#snippet row(row: Download)}
          {@const part = share(row)}
          <div class="row">
            <Artwork artworkId={row.artwork_id} size={42} radius="var(--r-xs)" />
            <div class="main">
              <span class="title truncate">{row.title}</span>
              <span class="sub truncate">
                {[row.artist, row.album].filter(Boolean).join(' · ')}
              </span>
              {#if row.state === 'fetching' || row.state === 'finishing'}
                <div
                  class="bar"
                  role="progressbar"
                  aria-label={t('downloads.savingOne', { title: row.title })}
                  aria-valuemin="0"
                  aria-valuemax="100"
                  aria-valuenow={part === null ? undefined : Math.round(part * 100)}
                >
                  <div class="fill" style:transform="scaleX({part ?? 0})"></div>
                </div>
              {/if}
            </div>
            <span class="side truncate" class:bad={row.state === 'failed'} title={row.reason}>
              {status(row)}
            </span>
            {#if row.state === 'done'}
              <button class="icon" aria-label={t('downloads.playOne', { title: row.title })} onclick={() => play(row)}>
                <Icon name="play" size={15} />
              </button>
            {:else if row.state === 'paused' || row.state === 'failed'}
              <button
                class="icon"
                aria-label={`${row.state === 'failed' ? t('downloads.retrySave') : t('common.resume')} ${row.title}`}
                title={row.state === 'failed' ? t('common.tryAgain') : t('common.resume')}
                onclick={() => downloads.resume([row.id])}
              >
                <Icon name="download" size={15} />
              </button>
            {:else}
              <button
                class="icon"
                aria-label={t('downloads.pauseOne', { title: row.title })}
                title={t('common.pause')}
                onclick={() => downloads.pause([row.id])}
              >
                <Icon name="pause" size={15} />
              </button>
            {/if}
            <button
              class="icon"
              aria-label={`${row.state === 'done' ? t('common.clear') : t('common.cancel')} ${row.title}`}
              title={row.state === 'done' ? t('downloads.takeOff') : t('common.cancel')}
              onclick={() => downloads.remove([row.id])}
            >
              <Icon name="close" size={15} />
            </button>
          </div>
        {/snippet}
      </VirtualList>
    </div>
  {/if}
</div>

<style>
  .screen {
    height: 100%;
    display: flex;
    flex-direction: column;
    min-height: 0;
    padding: 22px 24px 0;
    gap: 12px;
  }

  header {
    flex: none;
    display: flex;
    flex-wrap: wrap;
    align-items: flex-end;
    justify-content: space-between;
    gap: 12px;
  }

  h1 {
    font-family: var(--font-display);
    font-size: 22px;
  }

  p {
    margin: 0;
  }

  .faint {
    min-height: 16px;
    font-size: 12px;
    color: var(--text-faint);
  }

  .actions {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
  }

  .act {
    flex: none;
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

  .notice {
    flex: none;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 9px 12px;
    border-radius: var(--r-sm);
    background: var(--bg-surface);
    color: var(--text-muted);
    font-size: 12.5px;
  }

  /* A flex column, because that is what bounds the list inside it. */
  .list {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
  }

  .row {
    height: 100%;
    display: flex;
    align-items: center;
    gap: 12px;
    padding-inline: 10px;
  }

  .main {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 3px;
  }

  .title {
    font-size: 13.5px;
    font-weight: 500;
  }

  .sub,
  .side {
    font-size: 11.5px;
    color: var(--text-faint);
  }

  .side {
    flex: none;
    max-width: 40%;
    font-variant-numeric: tabular-nums;
  }

  .side.bad {
    color: var(--danger);
  }

  .bar {
    height: 3px;
    overflow: hidden;
    border-radius: 2px;
    background: var(--bg-hover);
  }

  .fill {
    height: 100%;
    background: var(--accent);
    transform-origin: left;
    transition: transform var(--t-med) linear;
  }

  .icon {
    flex: none;
    display: grid;
    place-items: center;
    width: 32px;
    height: 32px;
    border-radius: var(--r-sm);
    color: var(--text-muted);
    transition: background var(--t-fast) var(--ease-out);
  }

  .icon:hover {
    background: var(--bg-hover);
    color: var(--text);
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
