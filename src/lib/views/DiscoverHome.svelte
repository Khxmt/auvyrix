<script lang="ts">
  /** What Discover shows before anything is searched for: a banner, and shelves
   *  to browse. The lists come from the source and the greeting from the clock. */

  import { t } from '../i18n/index.svelte';
  import { onMount, untrack } from 'svelte';
  import Icon from '../icons/Icon.svelte';
  import Artwork from '../Artwork.svelte';
  import StreamArt from '../StreamArt.svelte';
  import DiscoverShelf from './DiscoverShelf.svelte';
  import type { RecentTrack, StreamItem } from '../ipc';
  import { discover, itemKeyOf } from '../stores/discover.svelte';
  import { jamendo } from '../stores/jamendo.svelte';
  import { ui } from '../stores/ui.svelte';
  import { clock } from '../stores/clock.svelte';

  /** Concerts the banner turns through. */
  const FEATURES = 5;

  let shown = $state(0);
  let scroller = $state<HTMLDivElement | undefined>();

  onMount(() => {
    if (scroller) scroller.scrollTop = discover.homeScroll;
    void discover.loadRecent();
  });

  // A string, so this runs when the day changes and not every minute.
  const today = $derived(clock.date);
  // Untracked past that: loading reads the shelves it is about to change.
  $effect(() => {
    const day = today;
    // Two more shelves once it is known that there is an ID for them.
    void jamendo.hasId;
    untrack(() => void discover.loadHome(day));
  });

  const shelves = $derived(discover.shelves);
  const onThisDay = $derived(shelves.today.items.length > 0);
  const features = $derived(
    (onThisDay ? shelves.today.items : shelves.trending.items).slice(0, FEATURES)
  );
  const feature = $derived(features[Math.min(shown, features.length - 1)] ?? null);

  /** The venue out of a concert's title, which otherwise repeats the artist
   *  and the date that are written under it. */
  function shortTitle(item: StreamItem): string {
    const venue = / live at (.+) on \d{4}-\d{2}-\d{2}/i.exec(item.title)?.[1];
    return venue && item.artist ? venue : item.title;
  }

  function byline(item: StreamItem): string {
    return [item.artist, item.date].filter(Boolean).join(' · ');
  }
</script>

{#snippet album(item: StreamItem)}
  <button class="tile" onclick={() => discover.open(item)} title={item.title}>
    <span class="cover">
      <StreamArt itemKey={item.key} fallbackKey={item.artist_key} fill />
    </span>
    <span class="name truncate">{shortTitle(item)}</span>
    <span class="by truncate">{byline(item)}</span>
  </button>
{/snippet}

{#snippet artist(item: StreamItem)}
  <button class="tile artist" onclick={() => discover.searchFor(item.title)}>
    <span class="cover">
      <StreamArt itemKey={item.key} fill radius="var(--r-full)" fallback="artist" />
    </span>
    <span class="name truncate">{item.title}</span>
  </button>
{/snippet}

{#snippet track(row: RecentTrack, index: number)}
  {@const key = itemKeyOf(row.path)}
  <button class="tile" onclick={() => discover.playRecent(index)} title={row.title}>
    <span class="cover">
      {#if row.artwork_id || !key}
        <Artwork artworkId={row.artwork_id} fill />
      {:else}
        <StreamArt itemKey={key} fill />
      {/if}
    </span>
    <span class="name truncate">{row.title}</span>
    <span class="by truncate">{row.subtitle}</span>
  </button>
{/snippet}

<div
  class="home"
  bind:this={scroller}
  onscroll={(e) => (discover.homeScroll = e.currentTarget.scrollTop)}
>
  <section class="banner" aria-label={t('discover.welcome')}>
    {#if feature}
      {#key feature.key}
        <div class="backdrop" aria-hidden="true">
          <StreamArt itemKey={feature.key} fallbackKey={feature.artist_key} fill radius="0" />
        </div>
      {/key}
    {/if}
    <div class="scrim" aria-hidden="true"></div>

    <div class="words">
      <h1>{clock.greeting}</h1>
      <p class="date">{clock.weekday}, {clock.day} · {clock.time}</p>
      {#if feature}
        <div class="feature">
          <p class="kicker">{onThisDay ? t('discover.playedToday') : t('discover.popularWeek')}</p>
          <p class="headline truncate" title={feature.title}>{shortTitle(feature)}</p>
          <p class="by truncate">{byline(feature)}</p>
        </div>
        <div class="actions">
          <button class="act primary" onclick={() => discover.openAndPlay(feature)}>
            <Icon name="play" size={14} />
            {t('common.play')}
          </button>
          <button class="act" onclick={() => discover.open(feature)}>{t('common.view')}</button>
          {#if features.length > 1}
            <div class="dots" role="group" aria-label={t('discover.featured')}>
              {#each features as item, i (item.key)}
                <button
                  class="dot"
                  class:on={item === feature}
                  aria-label={t('discover.featuredOf', { concert: byline(item), number: i + 1, total: features.length })}
                  aria-current={item === feature}
                  onclick={() => (shown = i)}
                ></button>
              {/each}
            </div>
          {/if}
        </div>
      {:else}
        <p class="by">
          {t('discover.blurb')}
        </p>
      {/if}
    </div>

    {#if feature}
      {#key feature.key}
        <button
          class="art"
          onclick={() => discover.open(feature)}
          aria-label={t('common.open', { title: feature.title })}
        >
          <StreamArt itemKey={feature.key} fallbackKey={feature.artist_key} fill />
        </button>
      {/key}
    {/if}
  </section>

  {#if discover.homeError}
    <div class="notice" role="alert">
      <span>{discover.homeError}</span>
      <span class="choices">
        {#if discover.homeErrorSource === 'jamendo'}
          <button
            class="act"
            onclick={() => {
              ui.go('settings');
              ui.openSettingsPage('streaming');
            }}
          >
            {t('discover.jamendoSettings')}
          </button>
        {/if}
        <button class="act" onclick={() => discover.loadHome(today)}>{t('common.tryAgain')}</button>
      </span>
    </div>
  {/if}

  {#if discover.recent.length > 0}
    <DiscoverShelf
      title={t('discover.shelf.recent')}
      items={discover.recent}
      key={(row: RecentTrack) => row.path}
      tile={track}
    />
  {/if}
  <DiscoverShelf
    title={t('discover.shelf.today', { day: clock.day })}
    items={shelves.today.items}
    loading={shelves.today.loading}
    key={(item: StreamItem) => item.key}
    tile={album}
  />
  <DiscoverShelf
    title={t('discover.shelf.trending')}
    items={shelves.trending.items}
    loading={shelves.trending.loading}
    key={(item: StreamItem) => item.key}
    tile={album}
  />
  <DiscoverShelf
    title={t('nav.artists')}
    items={shelves.artists.items}
    loading={shelves.artists.loading}
    key={(item: StreamItem) => item.key}
    tile={artist}
    round
  />
  <DiscoverShelf
    title={t('discover.shelf.netlabels')}
    items={shelves.netlabels.items}
    loading={shelves.netlabels.loading}
    key={(item: StreamItem) => item.key}
    tile={album}
  />
  <DiscoverShelf
    title={t('discover.shelf.fresh')}
    items={shelves.fresh.items}
    loading={shelves.fresh.loading}
    key={(item: StreamItem) => item.key}
    tile={album}
  />
  <DiscoverShelf
    title={t('discover.shelf.popular')}
    items={shelves.popular.items}
    loading={shelves.popular.loading}
    key={(item: StreamItem) => item.key}
    tile={album}
  />
  <DiscoverShelf
    title={t('discover.shelf.newest')}
    items={shelves.newest.items}
    loading={shelves.newest.loading}
    key={(item: StreamItem) => item.key}
    tile={album}
  />
</div>

<style>
  .home {
    flex: 1;
    min-height: 0;
    margin-inline: -24px;
    padding: 2px 24px 24px;
    overflow: hidden auto;
    display: flex;
    flex-direction: column;
    gap: 26px;
  }

  p {
    margin: 0;
  }

  .banner {
    position: relative;
    flex: none;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 24px;
    min-height: 216px;
    padding: 24px 28px;
    border-radius: var(--r-lg);
    overflow: hidden;
    isolation: isolate;
    background: linear-gradient(120deg, var(--accent-soft), transparent 70%), var(--bg-surface);
  }

  /* Its own colours and nothing more. Static, so it is composited once. */
  .backdrop {
    position: absolute;
    inset: -48px;
    z-index: -2;
    filter: blur(38px) saturate(1.3);
    opacity: 0.55;
  }

  .scrim {
    position: absolute;
    inset: 0;
    z-index: -1;
    background: linear-gradient(
      90deg,
      color-mix(in oklab, var(--bg-surface) 88%, transparent),
      color-mix(in oklab, var(--bg-surface) 35%, transparent)
    );
  }

  .words {
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 3px;
  }

  h1 {
    font-family: var(--font-display);
    font-size: 30px;
    line-height: 1.15;
  }

  .date {
    font-size: 13px;
    color: var(--text-muted);
  }

  .feature {
    min-width: 0;
    margin-top: 14px;
  }

  .kicker {
    font-size: 11.5px;
    font-weight: 600;
    color: var(--accent);
  }

  .headline {
    font-size: 17px;
    font-weight: 600;
  }

  .banner .by {
    font-size: 12.5px;
    color: var(--text-muted);
  }

  .actions {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
    margin-top: 12px;
  }

  .act {
    flex: none;
    display: inline-flex;
    align-items: center;
    gap: 7px;
    height: calc(var(--ctl-size) + 4px);
    padding-inline: 14px;
    border: 1px solid var(--border-strong);
    border-radius: var(--r-md);
    background: var(--bg-surface);
    color: var(--text);
    font-size: 12.5px;
    transition: background var(--t-fast) var(--ease-out);
  }

  .act:hover {
    background: var(--bg-elevated);
  }

  .act.primary {
    border-color: transparent;
    background: var(--accent);
    color: var(--on-accent);
    font-weight: 600;
  }

  .dots {
    display: flex;
    margin-left: 6px;
  }

  /* The dot is small and what is clicked is not. */
  .dot {
    width: 20px;
    height: 24px;
    display: grid;
    place-items: center;
  }

  .dot::before {
    content: '';
    width: 7px;
    height: 7px;
    border-radius: var(--r-full);
    background: var(--text);
    opacity: 0.3;
    transition: opacity var(--t-fast) var(--ease-out);
  }

  .dot:hover::before {
    opacity: 0.6;
  }

  .dot.on::before {
    opacity: 1;
  }

  .art {
    flex: none;
    width: 168px;
    height: 168px;
    border-radius: var(--art-radius);
    box-shadow: var(--shadow-2);
    transition: scale var(--t-fast) var(--ease-spring);
  }

  .art:hover {
    scale: 1.02;
  }

  .choices {
    flex: none;
    display: flex;
    gap: 8px;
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

  .tile {
    width: 100%;
    display: flex;
    flex-direction: column;
    gap: 2px;
    text-align: left;
    transition: scale var(--t-fast) var(--ease-spring);
  }

  .tile:hover {
    scale: 1.025;
  }

  .tile:active {
    scale: var(--press-scale);
  }

  /* Square whatever is in it: without the zero, a tall poster makes a tall
     tile. */
  .cover {
    display: block;
    width: 100%;
    aspect-ratio: 1;
    min-height: 0;
    margin-bottom: 6px;
  }

  .tile .name,
  .tile .by {
    max-width: 100%;
  }

  .tile .name {
    font-size: 12.5px;
    font-weight: 600;
    color: var(--text);
  }

  .tile .by {
    font-size: 11px;
    color: var(--text-faint);
  }

  .tile.artist {
    align-items: center;
  }
</style>
