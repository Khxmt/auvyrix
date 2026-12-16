<script lang="ts">
  /** The full-screen player.
   *
   *  Three things make this screen rather than a bigger now-playing bar: the
   *  artwork is large enough to be worth looking at, the covers either side of
   *  it can be dragged into place, and the format readout has room to be
   *  explicit about what the engine actually opened.
   *
   *  Everything it shows about playback comes from the engine through
   *  `player`. Nothing here infers state — least of all `bitPerfect`, which
   *  only the engine can know, having negotiated the format and bypassed (or
   *  not) the DSP chain. */

  import Icon from '../icons/Icon.svelte';
  import Artwork from '../Artwork.svelte';
  import Slider from '../Slider.svelte';
  import { artworkUrl } from '../artwork';
  import { player, formatTime } from '../stores/player.svelte';
  import { playlist } from '../stores/playlist.svelte';
  import { library } from '../stores/library.svelte';
  import { ui } from '../stores/ui.svelte';
  import { playSharedArt } from '../shared-art';

  /** Gap between the pager's covers, in pixels. Part of the slide distance,
   *  so it lives in script rather than only in CSS. */
  const GAP = 28;

  /** Fraction of a slide a drag must cover to count as a track change. Below
   *  it the cover springs back, which is how a drag says "not that". */
  const COMMIT_RATIO = 0.35;

  let pagerW = $state(0);
  let pagerH = $state(0);
  let heroEl = $state<HTMLDivElement | undefined>();

  /** Cover edge: half the width, but never taller than the space it has. */
  const edge = $derived(
    Math.round(Math.max(150, Math.min(pagerW * 0.52, pagerH - 16, 420)))
  );
  const slide = $derived(edge + GAP);

  /** The engine owns the title; the library supplies what the engine cannot
   *  know — the cover, and the album for a file whose tags it has not read. */
  const artworkId = $derived(
    library.nowPlaying?.artwork_id ?? playlist.current?.artworkId ?? null
  );
  const artist = $derived(
    player.track?.artist || library.nowPlaying?.artist || playlist.current?.subtitle || ''
  );
  const album = $derived(player.track?.album || library.nowPlaying?.album || '');

  // --- backdrop ------------------------------------------------------------
  // The blurred cover is the same 320px thumbnail, scaled up and blurred. A
  // static filter on a small image is composited once; blurring a full-size
  // cover every frame is what makes this effect expensive elsewhere.
  let backdrop = $state<string | null>(null);

  $effect(() => {
    const key = artworkId;
    if (!key) {
      backdrop = null;
      return;
    }
    let current = true;
    artworkUrl(key).then((url) => {
      if (current) backdrop = url;
    });
    return () => {
      current = false;
    };
  });

  // --- the art pager -------------------------------------------------------

  let offset = $state(0);
  let dragging = $state(false);
  let animate = $state(true);
  let startX = 0;
  /** Set when a released drag went far enough; applied once the cover has
   *  finished sliding, so the artwork does not change under the animation. */
  let pending: 'next' | 'previous' | null = null;

  function onPointerDown(e: PointerEvent) {
    if (e.button !== 0 || !player.hasTrack) return;
    (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
    dragging = true;
    animate = false;
    startX = e.clientX - offset;
  }

  function onPointerMove(e: PointerEvent) {
    if (!dragging) return;
    const raw = e.clientX - startX;
    // Rubber-band at the ends: dragging towards a track that is not there
    // moves a third as far, which says "nothing that way" without stopping
    // dead under the finger.
    const blocked = (raw < 0 && !playlist.hasNext) || (raw > 0 && !playlist.hasPrevious);
    offset = blocked ? raw / 3 : raw;
  }

  function onPointerUp(e: PointerEvent) {
    if (!dragging) return;
    (e.currentTarget as HTMLElement).releasePointerCapture(e.pointerId);
    dragging = false;
    animate = true;

    const threshold = slide * COMMIT_RATIO;
    const target =
      offset <= -threshold && playlist.hasNext
        ? -slide
        : offset >= threshold && playlist.hasPrevious
          ? slide
          : 0;

    if (target === 0) {
      offset = 0;
      return;
    }

    pending = target < 0 ? 'next' : 'previous';
    // A drag that happened to land exactly on the target fires no transition,
    // so there would be no `transitionend` to finish the move and the pager
    // would sit off-centre until the next gesture.
    if (offset === target) commit();
    else offset = target;
  }

  function onTrackTransitionEnd(e: TransitionEvent) {
    // `transitionend` bubbles, and the covers inside the rail have transitions
    // of their own. Without this guard a neighbour's transition would commit
    // the track change early, part-way through the slide.
    if (e.target !== e.currentTarget || e.propertyName !== 'transform') return;
    commit();
  }

  /** Apply a committed drag once the slide has finished.
   *
   *  The index moves here rather than on release so the covers do not swap
   *  mid-animation. The pager is then snapped back to centre with transitions
   *  off, because the new current cover is already where the old neighbour
   *  just slid to. */
  function commit() {
    if (!pending) return;
    const move = pending;
    pending = null;
    animate = false;
    offset = 0;

    // Not `playlist.previous()`: that restarts the current track when it is
    // more than a few seconds in, which is right for a button and wrong for a
    // gesture that has already moved the cover off screen.
    if (move === 'next') playlist.next();
    else playlist.playAt(playlist.index - 1);

    // Two frames: one for the snapped-back transform to paint, one before
    // transitions are allowed to matter again.
    requestAnimationFrame(() => requestAnimationFrame(() => (animate = true)));
  }

  function onKeyDown(e: KeyboardEvent) {
    if (e.key === 'Escape') {
      ui.closePlayer();
    } else if (e.key === 'ArrowRight' && playlist.hasNext) {
      playlist.next();
    } else if (e.key === 'ArrowLeft' && playlist.hasPrevious) {
      playlist.playAt(playlist.index - 1);
    } else {
      return;
    }
    e.preventDefault();
  }

  /** Grow the hero out of whatever cover was clicked to get here. */
  $effect(() => {
    playSharedArt(heroEl, ui.playerArtOrigin);
  });

  const seekable = $derived(player.hasTrack && player.duration > 0);
</script>

<div
  class="player"
  role="dialog"
  aria-modal="true"
  aria-label="Now playing"
  tabindex="-1"
  onkeydown={onKeyDown}
>
  {#if backdrop}
    <div class="backdrop" aria-hidden="true">
      <img src={backdrop} alt="" />
    </div>
  {/if}

  <header class="bar">
    <button class="icon" onclick={() => ui.closePlayer()} aria-label="Close the player">
      <Icon name="chevronDown" size={20} />
    </button>
    <p class="source truncate">{playlist.source ?? 'Now playing'}</p>
    <span class="spacer"></span>
  </header>

  <div
    class="pager"
    bind:clientWidth={pagerW}
    bind:clientHeight={pagerH}
    onpointerdown={onPointerDown}
    onpointermove={onPointerMove}
    onpointerup={onPointerUp}
    onpointercancel={onPointerUp}
    role="group"
    aria-label="Artwork — drag to change track"
  >
    <div
      class="rail"
      class:animate
      style:gap="{GAP}px"
      style:transform="translateX({offset}px)"
      ontransitionend={onTrackTransitionEnd}
    >
      <div class="slot side" style:width="{edge}px">
        {#if playlist.previousItem}
          <Artwork artworkId={playlist.previousItem.artworkId} size={edge} radius="var(--r-lg)" />
        {/if}
      </div>

      <div class="slot" style:width="{edge}px">
        <div bind:this={heroEl} class="hero">
          <Artwork {artworkId} size={edge} radius="var(--r-lg)" />
        </div>
      </div>

      <div class="slot side" style:width="{edge}px">
        {#if playlist.nextItem}
          <Artwork artworkId={playlist.nextItem.artworkId} size={edge} radius="var(--r-lg)" />
        {/if}
      </div>
    </div>
  </div>

  <div class="meta">
    <h1 class="truncate">{player.track?.title ?? 'Nothing playing'}</h1>
    <p class="truncate">
      {artist || 'Unknown artist'}{album ? ` — ${album}` : ''}
    </p>
  </div>

  <div class="seek">
    <span class="time">{formatTime(player.displayPosition)}</span>
    <Slider
      value={player.progress}
      onInput={(r) => player.scrubTo(r)}
      onCommit={(r) => player.seekTo(r)}
      disabled={!seekable}
      label="Seek"
    />
    <span class="time">{formatTime(player.duration)}</span>
  </div>

  <div class="transport">
    <button
      class="icon"
      disabled={!playlist.hasPrevious && player.position <= 3}
      onclick={() => playlist.previous()}
      aria-label="Previous track"
    >
      <Icon name="prev" size={22} />
    </button>
    <button
      class="icon primary"
      disabled={!player.hasTrack}
      onclick={() => player.toggle()}
      aria-label={player.isPlaying ? 'Pause' : 'Play'}
    >
      <Icon name={player.isPlaying ? 'pause' : 'play'} size={24} />
    </button>
    <button
      class="icon"
      disabled={!playlist.hasNext}
      onclick={() => playlist.next()}
      aria-label="Next track"
    >
      <Icon name="next" size={22} />
    </button>
  </div>

  <div class="badges">
    {#if player.formatLabel}
      <span class="badge">{player.formatLabel}</span>
    {/if}
    {#if player.deviceRate > 0}
      <span class="badge">
        Device {player.deviceRate % 1000 === 0
          ? player.deviceRate / 1000
          : (player.deviceRate / 1000).toFixed(1)} kHz
      </span>
    {/if}
    {#if player.bitPerfect}
      <!-- Set by the engine alone: exclusive mode engaged, the DSP chain
           bypassed, and the device having accepted the source's exact rate and
           depth. The UI never derives it. -->
      <span class="badge exact"><span class="dot"></span> Bit-perfect</span>
    {:else if player.resampling}
      <span class="badge warn">Resampled by the mixer</span>
    {/if}
  </div>
</div>

<style>
  .player {
    position: absolute;
    inset: 0;
    z-index: 20;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 14px;
    padding: 0 24px 26px;
    background: var(--bg-base);
    overflow: hidden;
    animation: lift var(--t-med) var(--ease-out);
  }

  @keyframes lift {
    from {
      opacity: 0;
      translate: 0 14px;
    }
    to {
      opacity: 1;
      translate: 0 0;
    }
  }

  /* --- backdrop --- */

  .backdrop {
    position: absolute;
    inset: 0;
    z-index: -1;
    overflow: hidden;
  }

  .backdrop img {
    width: 100%;
    height: 100%;
    object-fit: cover;
    /* Static, never animated. The source is a 320px thumbnail, so the blur
       is cheap and the scale hides its edges. */
    filter: blur(58px) saturate(1.5);
    scale: 1.25;
    opacity: 0.4;
  }

  /* Keeps the text readable whatever the cover happens to be. */
  .backdrop::after {
    content: "";
    position: absolute;
    inset: 0;
    background: linear-gradient(
      to bottom,
      color-mix(in oklab, var(--bg-base) 55%, transparent),
      var(--bg-base)
    );
  }

  /* --- chrome --- */

  .bar {
    flex: none;
    display: flex;
    align-items: center;
    gap: 12px;
    width: 100%;
    height: 56px;
  }

  .source {
    flex: 1;
    min-width: 0;
    margin: 0;
    text-align: center;
    font-size: 11.5px;
    font-weight: 600;
    letter-spacing: 0.06em;
    text-transform: uppercase;
    color: var(--text-faint);
  }

  .bar .spacer {
    width: var(--ctl-size);
  }

  /* --- pager --- */

  .pager {
    flex: 1;
    min-height: 0;
    width: 100%;
    display: grid;
    place-items: center;
    /* The drag owns the pointer; without this a touch scrolls the screen
       instead of moving the cover. */
    touch-action: none;
  }

  .rail {
    display: flex;
    align-items: center;
    will-change: transform;
  }

  .rail.animate {
    transition: transform var(--t-med) var(--ease-out);
  }

  .slot {
    flex: none;
    display: grid;
    place-items: center;
  }

  .side {
    opacity: 0.45;
    scale: 0.88;
  }

  .hero {
    box-shadow: var(--shadow-3);
    border-radius: var(--r-lg);
  }

  /* --- text and controls --- */

  .meta {
    flex: none;
    width: min(100%, 520px);
    text-align: center;
  }

  .meta h1 {
    font-family: var(--font-display);
    font-size: 21px;
  }

  .meta p {
    margin: 3px 0 0;
    font-size: 13px;
    color: var(--text-muted);
  }

  .seek {
    flex: none;
    display: flex;
    align-items: center;
    gap: 11px;
    width: min(100%, 520px);
  }

  .time {
    flex: none;
    width: 44px;
    font-size: 11.5px;
    font-variant-numeric: tabular-nums;
    color: var(--text-faint);
  }

  .time:last-child {
    text-align: right;
  }

  .transport {
    flex: none;
    display: flex;
    align-items: center;
    gap: 10px;
  }

  .icon {
    display: grid;
    place-items: center;
    width: var(--ctl-size);
    height: var(--ctl-size);
    flex: none;
    border-radius: var(--ctl-radius);
    background: var(--skin-ctl-bg);
    color: var(--text-muted);
    transition:
      background var(--t-fast) var(--ease-out),
      color var(--t-fast) var(--ease-out),
      scale var(--t-fast) var(--ease-spring);
  }

  .icon:hover:not(:disabled) {
    background: var(--skin-ctl-bg-active);
    color: var(--text);
  }

  .icon:active:not(:disabled) {
    scale: var(--press-scale);
  }

  .icon:disabled {
    opacity: 0.35;
    cursor: default;
  }

  .primary {
    width: calc(var(--ctl-size-primary) + 10px);
    height: calc(var(--ctl-size-primary) + 10px);
    background: var(--accent);
    color: var(--on-accent);
  }

  .primary:hover:not(:disabled) {
    background: var(--accent);
    color: var(--on-accent);
  }

  /* --- badges --- */

  .badges {
    flex: none;
    display: flex;
    flex-wrap: wrap;
    justify-content: center;
    gap: 7px;
  }

  .badge {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 3px 10px;
    border: 1px solid var(--border);
    border-radius: var(--r-full);
    font-size: 11px;
    font-weight: 600;
    color: var(--text-faint);
  }

  .badge.exact {
    border-color: var(--accent-soft);
    background: var(--accent-soft);
    color: var(--accent);
  }

  .badge.warn {
    color: var(--warning);
  }

  .dot {
    width: 6px;
    height: 6px;
    border-radius: var(--r-full);
    background: var(--accent);
  }
</style>
