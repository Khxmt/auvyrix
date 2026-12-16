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
  import TransportModes from '../TransportModes.svelte';
  import { artworkUrl, preloadArtwork } from '../artwork';
  import { player, formatTime } from '../stores/player.svelte';
  import { playlist, type PlaylistItem } from '../stores/playlist.svelte';
  import { library } from '../stores/library.svelte';
  import { ui } from '../stores/ui.svelte';
  import { settings } from '../stores/settings.svelte';
  import { playSharedArt } from '../shared-art';

  interface Props {
    /** Exit animation in flight. The shell owns the timer that unmounts
     *  this view when it elapses; this view only plays the fade-and-drop
     *  (see `.closing` in the styles) and ignores input meanwhile. */
    closing?: boolean;
  }

  let { closing = false }: Props = $props();

  /** Gap between the pager's covers, in pixels. Part of the slide distance,
   *  so it lives in script rather than only in CSS. */
  const GAP = 28;

  /** Fraction of a slide a drag must cover to count as a track change. Below
   *  it the cover springs back, which is how a drag says "not that". */
  const COMMIT_RATIO = 0.35;

  let pagerW = $state(0);
  let pagerH = $state(0);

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
  //
  // `blend` is how the player ships; `default` is the plain presentation, the
  // cover on the app surface. Gated on the setting rather than hidden by it, so
  // the thumbnail is not even fetched when it would not be shown.
  const blending = $derived(settings.artBackdrop === 'blend');

  let backdrop = $state<string | null>(null);

  $effect(() => {
    const key = blending ? artworkId : null;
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
  //
  // Covers are keyed by track identity and positioned by their distance
  // from the current index plus the drag fraction. The centre cover is
  // therefore the *same element* before and after a committed drag: it
  // slides to centre at full scale, and when the index catches up it is
  // already there — no image swap, no snap from 88% scale back to full.
  // (The previous positional-slot pager popped at exactly that moment.)

  let pagerEl = $state<HTMLDivElement | undefined>();
  /** Drag/settle offset, in slide units: -1 is "next cover centred". */
  let frac = $state(0);
  let dragging = $state(false);
  let animate = $state(true);
  let startX = 0;
  /** Set when a released drag went far enough; applied once the cover has
   *  finished sliding, so the index does not change under the animation. */
  let pending: 'next' | 'previous' | null = null;

  interface PagerEntry {
    item: PlaylistItem;
    index: number;
  }

  // The window around the current track. ±2 rather than ±1 so the cover
  // after the incoming one is already rendered (faded out by distance)
  // when a drag commits, instead of popping in at the edge.
  const windowItems = $derived.by<PagerEntry[]>(() => {
    if (playlist.index < 0) return [];
    const out: PagerEntry[] = [];
    const lo = Math.max(0, playlist.index - 2);
    const hi = Math.min(playlist.items.length - 1, playlist.index + 2);
    for (let i = lo; i <= hi; i += 1) {
      const item = playlist.items[i];
      if (item) out.push({ item, index: i });
    }
    return out;
  });

  /** Each window cover with the transform its position implies. Opacity is
   *  a function of distance from centre, so it interpolates continuously
   *  through a drag and through the settle after one, and covers past ±1
   *  fade out entirely by ±2. Neighbours rest at 70% opacity — at 45% they
   *  read as haze over the blurred backdrop rather than as covers, and the
   *  hero's full opacity plus shadow carry the hierarchy on their own.
   *  Size deliberately is not: every cover slides
   *  at full size. An earlier version scaled neighbours to 88% and grew
   *  them as they arrived, which read as the whole art zooming on every
   *  track change (measured at runtime: computed scaleX animated
   *  0.88 → 1.0 across a button-driven Next). Sliding, not zooming, is
   *  the motion a pager asks for. */
  const covers = $derived(
    windowItems.map((entry) => {
      const pos = entry.index - playlist.index + frac;
      const dist = Math.abs(pos);
      const near = Math.min(1, dist);
      const opacity = dist <= 1 ? 1 - 0.3 * near : Math.max(0, 0.7 * (2 - dist));
      return {
        ...entry,
        transform: `translateX(${pos * slide}px)`,
        opacity,
        zIndex: Math.round(10 - dist)
      };
    })
  );

  // Decode the neighbours' large renditions before a drag asks for them.
  $effect(() => {
    void playlist.index;
    for (const entry of windowItems) preloadArtwork(entry.item.artworkId, true);
  });

  function onPointerDown(e: PointerEvent) {
    if (e.button !== 0 || !player.hasTrack || closing) return;
    (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
    dragging = true;
    animate = false;
    startX = e.clientX;
  }

  function onPointerMove(e: PointerEvent) {
    if (!dragging) return;
    const raw = (e.clientX - startX) / slide;
    // Rubber-band at the ends: dragging towards a track that is not there
    // moves a third as far, which says "nothing that way" without stopping
    // dead under the finger.
    const blocked = (raw < 0 && !playlist.hasNext) || (raw > 0 && !playlist.hasPrevious);
    frac = Math.max(-1.25, Math.min(1.25, blocked ? raw / 3 : raw));
  }

  function onPointerUp(e: PointerEvent) {
    if (!dragging) return;
    (e.currentTarget as HTMLElement).releasePointerCapture(e.pointerId);
    dragging = false;
    animate = true;

    const target =
      frac <= -COMMIT_RATIO && playlist.hasNext
        ? -1
        : frac >= COMMIT_RATIO && playlist.hasPrevious
          ? 1
          : 0;

    if (target === 0) {
      frac = 0;
      return;
    }

    pending = target < 0 ? 'next' : 'previous';
    // A drag that happened to land exactly on the target fires no transition,
    // so there would be no `transitionend` to finish the move and the pager
    // would sit off-centre until the next gesture.
    if (frac === target) commitDrag();
    else frac = target;
  }

  function onCoverTransitionEnd(e: TransitionEvent) {
    // `transitionend` bubbles from every cover and from the Artwork fade
    // inside them. Only a cover wrapper's own transform transition means
    // the settle has finished.
    if (!pending || e.propertyName !== 'transform') return;
    if (!(e.target instanceof HTMLElement) || !('item' in e.target.dataset)) return;
    commitDrag();
  }

  /** Apply a committed drag once the slide has finished.
   *
   *  The index moves here rather than on release. Moving it by one while
   *  resetting `frac` by the same step leaves every rendered cover's
   *  computed position unchanged — `(rel ∓ 1) + (frac ± 1)` is the same
   *  product — so the snap back to `frac = 0` with transitions off is
   *  invisible, and the window's far edge (already faded out) absorbs the
   *  difference. */
  function commitDrag() {
    if (!pending) return;
    const move = pending;
    pending = null;
    animate = false;
    frac = 0;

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
    // A closing player is on its way out; keys (arrows included) do nothing.
    if (closing) return;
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

  /** Whether this open came from a cover, captured once at mount. A shared
   *  origin drops the entrance animation's translate (see CSS): the FLIP is
   *  the movement, and a translating ancestor would move the measured
   *  destination while the hero is flying to it. */
  const hadSharedOrigin = ui.playerArtOrigin !== null;

  /** Grow the hero out of whatever cover was clicked to get here. The
   *  origin is consumed: with keyed covers the current element changes
   *  identity on every track change, and replaying the FLIP then would
   *  grow each new cover out of a stale rectangle. */
  $effect(() => {
    const origin = ui.playerArtOrigin;
    if (!origin) return;
    ui.playerArtOrigin = null;
    const target = pagerEl?.querySelector<HTMLElement>('[data-current]');
    playSharedArt(target ?? undefined, origin);
  });

  let dialog = $state<HTMLDivElement | undefined>();

  /** Focus the dialog when it opens, and give focus back when it closes.
   *
   *  Without this the handler above never fires. The player is opened from the
   *  now-playing bar or from a detail screen, both of which leave focus on a
   *  button outside the overlay — the bar is not even inside `<main>` — so
   *  Escape and the arrow keys reached whatever was focused before and did
   *  nothing here. `aria-modal` says focus is inside; this is what makes that
   *  true. */
  $effect(() => {
    const opener = document.activeElement;
    dialog?.focus();
    return () => {
      if (opener instanceof HTMLElement && opener.isConnected) opener.focus();
    };
  });

  const seekable = $derived(player.hasTrack && player.duration > 0);
</script>

<div
  bind:this={dialog}
  class="player"
  class:shared={hadSharedOrigin}
  class:closing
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
    bind:this={pagerEl}
    bind:clientWidth={pagerW}
    bind:clientHeight={pagerH}
    onpointerdown={onPointerDown}
    onpointermove={onPointerMove}
    onpointerup={onPointerUp}
    onpointercancel={onPointerUp}
    ontransitionend={onCoverTransitionEnd}
    role="group"
    aria-label="Artwork — drag to change track"
  >
    {#if playlist.current}
      <div class="stage" style:width="{edge}px" style:height="{edge}px">
        {#each covers as cover (cover.item.path)}
          <div
            class="cover"
            class:animate
            class:current={cover.index === playlist.index}
            data-item={cover.item.path}
            data-current={cover.index === playlist.index ? true : undefined}
            style:transform={cover.transform}
            style:opacity={cover.opacity}
            style:z-index={cover.zIndex}
          >
            <Artwork
              artworkId={cover.index === playlist.index ? artworkId : cover.item.artworkId}
              size={edge}
              large
              radius="var(--r-lg)"
            />
          </div>
        {/each}
      </div>
    {:else}
      <Artwork {artworkId} size={edge} large radius="var(--r-lg)" />
    {/if}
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
    <TransportModes variant="screen" size={19} />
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
    /* The exit: opacity/translate transition to the `.closing` values
       below. A transition, not a keyframe animation, so reopening
       mid-exit reverses from wherever the fade has got to. */
    transition:
      opacity var(--t-med) var(--ease-out),
      translate var(--t-med) var(--ease-out);
  }

  /* The entrance `lift`, played in reverse: fade out while dropping
     14px. The shell unmounts this view one `--t-med` after the class
     lands (see App.svelte), which is also what the reduced-motion
     collapse shortens to nothing. */
  .player.closing {
    opacity: 0;
    translate: 0 14px;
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

  /* Under a shared-element open the entrance is opacity only: the FLIP
     supplies the movement, and `translate` here would move the hero's
     measured destination while it is still flying there. */
  .player.shared {
    animation-name: lift-fade;
  }

  @keyframes lift-fade {
    from {
      opacity: 0;
    }
    to {
      opacity: 1;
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

  /* The gradient axis reaching the player: a second layer over the scrim, so
     the accent ramp tints the cover rather than replacing the readability
     gradient underneath it. `none` at gradient: off, which costs no paint. */
  .backdrop::before {
    content: "";
    position: absolute;
    inset: 0;
    z-index: 1;
    background: var(--surface-gradient);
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

  .stage {
    position: relative;
    flex: none;
  }

  .cover {
    position: absolute;
    inset: 0;
    border-radius: var(--r-lg);
    will-change: transform, opacity;
  }

  .cover.animate {
    transition:
      transform var(--t-med) var(--ease-out),
      opacity var(--t-med) var(--ease-out);
  }

  .cover.current {
    box-shadow: var(--shadow-3);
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

  /* Fixed one-row height, reserved from mount: this row empties and
     refills as a track loads (format, device rate, bit-perfect badges come
     and go with the engine snapshot), and the pager above it was resizing
     every cover mid-transition to follow. Measured at runtime: the stage
     stepped 337 → 361 → 337px across a single Next click, ~200 ms of empty
     badges between tracks. A pager whose height depends on the current
     track's metadata zooms on every change; reserving the row ends it. */
  .badges {
    flex: none;
    display: flex;
    flex-wrap: nowrap;
    justify-content: center;
    align-items: center;
    gap: 7px;
    height: 26px;
    overflow: hidden;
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
