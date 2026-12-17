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
  import TransportButton from '../player/TransportButton.svelte';
  import VolumeKnob from '../player/VolumeKnob.svelte';
  import LyricsPanel from '../player/LyricsPanel.svelte';
  import DspPanel from '../dsp/DspPanel.svelte';
  import Led from '../dsp/Led.svelte';
  import PulseMark from '../PulseMark.svelte';
  import { artworkUrl, preloadArtwork } from '../artwork';
  import { player, formatTime } from '../stores/player.svelte';
  import { playlist, type PlaylistItem } from '../stores/playlist.svelte';
  import { library } from '../stores/library.svelte';
  import { ui } from '../stores/ui.svelte';
  import { settings } from '../stores/settings.svelte';
  import { dsp } from '../stores/dsp.svelte';
  import { playSharedArt } from '../shared-art';

  interface Props {
    /** Exit animation in flight. The shell owns the timer that unmounts
     *  this view when it elapses; this view only plays the fade-and-drop
     *  (see `.closing` in the styles) and ignores input meanwhile. */
    closing?: boolean;
  }

  let { closing = false }: Props = $props();

  /** How far apart the covers sit, as a fraction of one cover's edge. Below
   *  1 they overlap, so the hero's neighbours tuck in behind it: that overlap
   *  is what makes the row read as a stack with a front, rather than as a
   *  filmstrip of equals. */
  const STEP_RATIO = 0.55;

  /** How far each step away from the hero recedes, in pixels of Z against the
   *  pager's perspective. Apparent size falls out of this instead of being a
   *  separate scale: one step back is one step smaller, which is the whole
   *  reason for having a perspective at all. */
  const DEPTH = 190;

  /** How far an off-centre cover turns to face the middle, in degrees. Held
   *  at this angle past the first neighbour, so the covers deeper in the
   *  stack stay parallel instead of folding further away with every step. */
  const ANGLE = 16;

  /** Covers rendered either side of the current one. Three puts five on
   *  screen with two more decoded behind the fade, so a committed drag never
   *  pops a cover in at the edge. */
  const REACH = 3;

  /** Fraction of a step a drag must cover to count as a track change. Below
   *  it the cover springs back, which is how a drag says "not that". A
   *  shorter gesture than it was when every cover had to clear the one beside
   *  it, because a step is now narrower than a cover. */
  const COMMIT_RATIO = 0.4;

  let pagerW = $state(0);
  let pagerH = $state(0);

  /** Hero edge. A smaller fraction of the pager's width than the cover alone
   *  would want: the covers two steps out have to stay on screen for the
   *  stack to read as one, and they sit more than a cover's width from the
   *  centre. Still bounded by the height available, as it always was. */
  const edge = $derived(
    Math.round(Math.max(150, Math.min(pagerW * 0.4, pagerH - 16, 460)))
  );
  const step = $derived(edge * STEP_RATIO);

  /** The cover for whatever is playing.
   *
   *  The list's own row first and the library's second, which is not the order
   *  it reads in and is the point. The engine reports a track one event
   *  *after* the playlist has moved to it, and `library.nowPlaying` is cleared
   *  and re-fetched from that event (`stores/library.svelte.ts`), so for the
   *  frames in between the library still describes the track before this one.
   *  Reading it first meant every Next flashed the previous album's cover onto
   *  the incoming cover and then corrected itself. The library stays the
   *  fallback, for a file the scanner has never seen, whose row carries no
   *  key of its own. */
  const artworkId = $derived(
    playlist.current?.artworkId ?? library.nowPlaying?.artwork_id ?? null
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

  /** The stronger presentation of the same thing: the screen in three bands
   *  rather than one wash.
   *
   *    - the cover itself, unblurred and edge to edge, behind the deck;
   *    - a fade out of it across the band where the title sits;
   *    - below that, the cover's own colours and nothing more, carrying the
   *      controls.
   *
   *  Off by default, and meaningless without `blending` — that setting says
   *  whether the cover reaches the background at all, this one says how far
   *  it goes. */
  const coverBg = $derived(blending && settings.artCoverBg);

  /** Whether the deck is on screen at all.
   *
   *  Hiding it is only offered with `coverBg` on, and only honoured then: the
   *  cover in the background is what is left to look at, and a player with
   *  neither would be a title over a flat surface. The pager keeps its space
   *  in the column either way, so the controls do not jump up the screen when
   *  it goes — and it keeps its drag, so the art still changes track under
   *  the pointer with nothing drawn there. */
  const showDeck = $derived(!coverBg || !settings.artHideCarousel);

  let backdrop = $state<string | null>(null);

  // Only the plain wash is the player's to draw. The edge-to-edge
  // presentation reaches under the title bar and the nav rail, which are not
  // inside this view, so the shell mounts it instead
  // (`player/CoverBackdrop.svelte`); the player goes transparent and lets it
  // through.
  $effect(() => {
    const key = blending && !coverBg ? artworkId : null;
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
  //
  // The covers sit on a perspective and recede in Z either side of the hero,
  // overlapping enough to read as a deck: the track playing is at the front
  // and at full size, and the rest lean back behind it.

  let pagerEl = $state<HTMLDivElement | undefined>();
  /** Drag/settle offset, in steps: -1 is "next cover centred". */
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

  // The window around the current track: REACH either side, so the covers
  // past the ones on screen are already rendered (faded out by distance) when
  // a drag commits, instead of popping in at the edge.
  const windowItems = $derived.by<PagerEntry[]>(() => {
    if (playlist.index < 0) return [];
    const out: PagerEntry[] = [];
    const lo = Math.max(0, playlist.index - REACH);
    const hi = Math.min(playlist.items.length - 1, playlist.index + REACH);
    for (let i = lo; i <= hi; i += 1) {
      const item = playlist.items[i];
      if (item) out.push({ item, index: i });
    }
    return out;
  });

  /** Each window cover with the transform its position implies.
   *
   *  Position, depth, facing and opacity are every one of them a function of
   *  distance from centre, so they interpolate continuously through a drag
   *  and through the settle after one, and a cover has faded out entirely by
   *  the time it reaches REACH. Neighbours stay fairly opaque — at 45% they
   *  read as haze over the blurred backdrop rather than as covers, and the
   *  depth now carries the hierarchy opacity used to have to.
   *
   *  Size is deliberately not a scale of its own: the covers recede in Z
   *  against the pager's perspective, so a cover a step further back is a
   *  cover a step smaller for the same reason a real one would be. An earlier
   *  pager scaled neighbours to 88% and grew them as they arrived, which read
   *  as the whole art zooming on every track change (measured at runtime:
   *  computed scaleX animated 0.88 → 1.0 across a button-driven Next). What
   *  made that pop was the scale being a function of the *slot* a cover sat
   *  in rather than of where it is: slot-based, the hero snapped from 0.88
   *  back to full at the moment the index caught up, and with one cover on
   *  screen its growth was the only thing moving. Everything here is a
   *  function of `pos`, so that moment is invisible, and with five covers in
   *  the deck the change of size reads as the stack turning forward. */
  const covers = $derived(
    windowItems.map((entry) => {
      const pos = entry.index - playlist.index + frac;
      const dist = Math.abs(pos);
      /** Held at one step either side, so the deeper covers stay parallel. */
      const facing = Math.max(-1, Math.min(1, pos));
      const depth = Math.min(dist, REACH) * DEPTH;
      const opacity =
        dist <= 1
          ? 1 - 0.18 * dist
          : dist <= 2
            ? 0.82 - 0.27 * (dist - 1)
            : Math.max(0, 0.55 * (REACH - dist));
      return {
        ...entry,
        transform:
          `translateX(${pos * step}px) translateZ(${-depth}px) ` +
          `rotateY(${facing * ANGLE}deg)`,
        opacity,
        // Spread out, so two covers crossing mid-drag cannot trade places on
        // a rounding difference.
        zIndex: Math.round(100 - dist * 10)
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

  function applyDrag(clientX: number) {
    const raw = (clientX - startX) / step;
    // Rubber-band at the ends: dragging towards a track that is not there
    // moves a third as far, which says "nothing that way" without stopping
    // dead under the finger.
    const blocked = (raw < 0 && !playlist.hasNext) || (raw > 0 && !playlist.hasPrevious);
    frac = Math.max(-1.25, Math.min(1.25, blocked ? raw / 3 : raw));
  }

  /** The pointer position waiting for the next frame, and the frame it waits
   *  for. A precision mouse or touchpad reports faster than the display
   *  refreshes, and each report would otherwise rewrite seven covers'
   *  transforms for one painted frame. Coalescing to one write per frame
   *  gives the compositor the same result for a fraction of the work. */
  let queuedX: number | null = null;
  let frame = 0;

  function onPointerMove(e: PointerEvent) {
    if (!dragging) return;
    queuedX = e.clientX;
    if (frame) return;
    frame = requestAnimationFrame(() => {
      frame = 0;
      if (queuedX !== null) applyDrag(queuedX);
    });
  }

  function dropQueuedDrag() {
    if (frame) cancelAnimationFrame(frame);
    frame = 0;
    queuedX = null;
  }

  // A drag interrupted by the player closing must not leave a frame queued
  // against a component that is gone.
  $effect(() => dropQueuedDrag);

  function onPointerUp(e: PointerEvent) {
    if (!dragging) return;
    // The last report may still be waiting for a frame, and the decision
    // below is about where the drag ended, not where it was a frame ago.
    if (queuedX !== null) applyDrag(queuedX);
    dropQueuedDrag();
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
    } else if ((e.key === 'l' || e.key === 'L') && player.hasTrack) {
      toggleLyrics();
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

  // --- lyrics --------------------------------------------------------------
  //
  // Open at mount from the setting, then the header button's to toggle —
  // the setting is the default for a session in the player, not a lock: a
  // track with no lyrics is reason enough to shut it mid-song, and opening
  // the player again re-reads the choice. The panel itself owns the scan
  // (see `player/LyricsPanel.svelte`); this view only decides it is up.
  let lyricsOpen = $state(settings.lyricsShowByDefault);

  // --- sound ---------------------------------------------------------------
  //
  // The DSP panel opens under the stage — under the lyrics when those are up,
  // since they share that row — rather than over it. The artwork, the title
  // and the transport stay where they are and the panel takes the space
  // between them and the seek bar, so reaching for a fader never costs sight
  // of what is playing.
  //
  // Shut by default, every time. Unlike the lyrics viewer this has no
  // "open with the player" setting: the panel is tall, and a screen that
  // opens on a bench of faders is a screen that has forgotten it is a player.
  let soundOpen = $state(false);

  function toggleSound() {
    soundOpen = !soundOpen;
  }

  function toggleLyrics() {
    lyricsOpen = !lyricsOpen;
  }

  function seekToLine(seconds: number) {
    if (player.duration > 0) player.seekTo(seconds / player.duration);
  }
</script>

<div
  bind:this={dialog}
  class="player"
  class:shared={hadSharedOrigin}
  class:bare={coverBg}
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
    <!-- The mark again, bigger and with its bloom, because the deck is where a
         piece of hardware puts its lamp. It is the same component the title bar
         carries, breathing off the same setting, so the two can never be lit
         differently. Decorative: the source beside it is what says where you
         are. -->
    <PulseMark size={22} breathing={settings.pulseBreathing} glow />
    <p class="source truncate">{playlist.source ?? 'Now playing'}</p>
    <TransportButton
      label={lyricsOpen ? 'Hide lyrics' : 'Show lyrics'}
      active={lyricsOpen}
      disabled={!player.hasTrack}
      onclick={toggleLyrics}
    >
      <Icon name="lyrics" size={19} />
    </TransportButton>
    <!-- Not disabled without a track: the chain is a setting, and someone who
         wants to flatten an EQ before pressing play should not have to press
         play first.

         The lamp under the key is why the button is worth looking at while the
         panel is shut: an equaliser that is in the path is an equaliser that
         has taken the bit-perfect badge off, and that should be visible
         without opening a panel to find out. It is set into the player's
         surface below the key rather than tucked against the glyph, because
         that is where an indicator sits on a piece of hardware — under the
         switch it reports, not on it. -->
    <div class="sound-key">
      <TransportButton
        label={soundOpen ? 'Hide the sound panel' : 'Equaliser and sound'}
        active={soundOpen}
        onclick={toggleSound}
      >
        <Icon name="equalizer" size={19} />
      </TransportButton>
      <span class="lamp">
        <Led
          on={dsp.enabled && dsp.eqEnabled}
          color={settings.led.eq}
          size={12}
          label="Equaliser"
          title="Equaliser"
        />
      </span>
    </div>
  </header>

  <div class="stage-row" class:with-lyrics={lyricsOpen}>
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
    {#if playlist.current && showDeck}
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
            <!-- Its own row's key, always: a cover must not change picture
                 because it became the current one. Only a row with no key at
                 all defers to the library, and then only the current one,
                 which is the only row the library has been asked about. -->
            <Artwork
              artworkId={cover.item.artworkId ??
                (cover.index === playlist.index ? artworkId : null)}
              size={edge}
              large
              radius="var(--r-lg)"
            />
          </div>
        {/each}
      </div>
    {:else if showDeck}
      <Artwork {artworkId} size={edge} large radius="var(--r-lg)" />
    {/if}
  </div>

  {#if lyricsOpen}
    <div class="lyrics-slot">
      <LyricsPanel
        path={player.track?.path ?? null}
        position={player.displayPosition}
        playing={player.isPlaying && player.scrubbing === null}
        onSeek={seekToLine}
      />
    </div>
  {/if}
  </div>

  {#if soundOpen}
    <!-- Its own scroll region: the panel is taller than the space under the
         artwork on a short window, and the transport below it must not be
         pushed off the screen to reach a fader. -->
    <div class="sound-slot">
      <DspPanel compact />
    </div>
  {/if}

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
      variant={settings.seekStyle}
      animated={player.isPlaying}
    />
    <span class="time">{formatTime(player.duration)}</span>
  </div>

  <!-- Shuffle and repeat sit either side of the row rather than together on
       the left, so play/pause is in the middle of the transport. -->
  <div class="transport">
    <TransportModes show="shuffle" size={19} />
    <TransportButton
      label="Previous track"
      disabled={!playlist.hasPrevious && player.position <= 3}
      onclick={() => playlist.previous()}
    >
      <Icon name="prev" size={22} />
    </TransportButton>
    <TransportButton
      label={player.isPlaying ? 'Pause' : 'Play'}
      tone="primary"
      size="xl"
      disabled={!player.hasTrack}
      onclick={() => player.toggle()}
    >
      <Icon name={player.isPlaying ? 'pause' : 'play'} size={24} />
    </TransportButton>
    <TransportButton
      label="Next track"
      disabled={!playlist.hasNext}
      onclick={() => playlist.next()}
    >
      <Icon name="next" size={22} />
    </TransportButton>
    <TransportModes show="repeat" size={19} />
  </div>

  <!-- Volume lives here as well as on the now-playing bar, because the bar is
       hidden while this screen is up (see App.svelte): without it the only way
       to change the level would be to close the player. -->
  <div class="volume">
    <TransportButton
      label={player.muted ? 'Unmute' : 'Mute'}
      size="sm"
      onclick={() => player.toggleMute()}
    >
      <Icon name={player.muted || player.volume === 0 ? 'volumeMute' : 'volume'} size={18} />
    </TransportButton>
    <VolumeKnob value={player.volume} onInput={(v) => player.setVolume(v)} size={54} />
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

  /* Nothing of its own to paint: the cover behind the whole window is showing
     through this view, and the shell has already hidden what was underneath
     (see `.shell.art-window` in App.svelte). */
  .player.bare {
    background: transparent;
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

  /* --- stage (artwork, and lyrics beside it when open) --- */

  /* The pager and the lyrics viewer share this row: the viewer takes its
     column on the right and the pager — which sizes the hero cover from its
     own box — gives the width back, so the art shrinks to fit beside the
     words rather than the words covering it. Shut, the row is the pager
     alone, exactly as it was. */
  .stage-row {
    flex: 1;
    min-height: 0;
    width: 100%;
    display: flex;
    align-items: stretch;
    gap: 18px;
  }

  .lyrics-slot {
    flex: none;
    width: min(400px, 42%);
    min-width: 0;
    min-height: 0;
    animation: lyrics-in var(--t-med) var(--ease-out);
  }

  @keyframes lyrics-in {
    from {
      opacity: 0;
      translate: 12px 0;
    }
    to {
      opacity: 1;
      translate: 0 0;
    }
  }

  /* The dot on the sound key: lit while any stage is engaged. Static, and
     outside the icon so it does not move with it. */
  /* The sound key and its lamp. The lamp is positioned out of flow so the
     header keeps its height whatever `--ctl-size` the skin sets: it hangs into
     the 14px gap below the bar, which is the player's own surface and is empty
     at this edge — the artwork below is centred. */
  .sound-key {
    position: relative;
    display: grid;
    place-items: center;
    flex: none;
  }

  /* A wrapper this component owns, rather than reaching into the lamp with
     `:global`: the two rules would have equal specificity and the winner would
     come down to stylesheet order between components, which nothing here
     controls. */
  .sound-key .lamp {
    position: absolute;
    top: calc(100% + 3px);
    left: 50%;
    translate: -50% 0;
    line-height: 0;
  }

  /* The sound panel, under the stage and above the title. Its own scroller,
     and a bounded share of the height: the player is still a player with the
     panel open, so the artwork keeps the room it needs to be worth looking
     at. */
  .sound-slot {
    flex: none;
    width: 100%;
    max-height: min(46vh, 420px);
    overflow-y: auto;
    overflow-x: hidden;
    padding-right: 2px;
    animation: sound-in var(--t-med) var(--ease-out);
  }

  @keyframes sound-in {
    from {
      opacity: 0;
      translate: 0 -10px;
    }
    to {
      opacity: 1;
      translate: 0 0;
    }
  }

  /* With the panel up the stage gives ground rather than the transport: the
     covers shrink, the keys stay where the hand expects them. */
  .player:has(.sound-slot) .stage-row {
    min-height: 120px;
  }

  /* Shrinking window, two steps. First the lyrics column gives ground
     (narrower slot, tighter gap) while the panel's own measured scale
     shrinks its type to fit; then, too narrow for two columns at any type
     size, the words go under the cover and share the height with it. */
  @media (width < 980px) {
    .stage-row {
      gap: 12px;
    }

    .lyrics-slot {
      width: min(340px, 40%);
    }
  }

  @media (width < 760px) {
    .stage-row.with-lyrics {
      flex-direction: column;
    }

    .lyrics-slot {
      width: 100%;
      flex: 1;
    }
  }

  /* --- pager --- */

  .pager {
    flex: 1;
    min-height: 0;
    width: 100%;
    display: grid;
    place-items: center;
    /* The depth the covers lean back into. Deep enough that the stack reads
       as a stack rather than a fisheye: against 1200px, a cover 190px back is
       86% the size of the one in front of it, and the one behind that 76%. */
    perspective: 1200px;
    /* The drag owns the pointer; without this a touch scrolls the screen
       instead of moving the cover. */
    touch-action: none;
  }

  /* The covers are grandchildren of the element carrying the perspective, so
     without this they would be flattened onto the stage and `translateZ`
     would do nothing at all. */
  .stage {
    position: relative;
    flex: none;
    transform-style: preserve-3d;
  }

  .cover {
    position: absolute;
    inset: 0;
    border-radius: var(--r-lg);
    /* A turned cover has nothing worth seeing from behind, and leaving the
       back face drawable flickers along the edge as it crosses the stack. */
    backface-visibility: hidden;
    box-shadow: var(--shadow-2);
    will-change: transform, opacity;
  }

  /* The front of the deck carries more weight under it, and the weight has to
     arrive with the cover rather than with the class. `.current` lands the
     instant the index changes, half-way through the covers' move, so a
     `box-shadow` swapped there popped on every track change; on its own
     element it crosses over by opacity instead, and an outer shadow paints
     only outside the border box, so this never touches the art. */
  .cover::after {
    content: "";
    position: absolute;
    inset: 0;
    border-radius: inherit;
    box-shadow: var(--shadow-3);
    opacity: 0;
    pointer-events: none;
    transition: opacity var(--t-med) var(--ease-out);
  }

  /* Still `--t-med`, and deliberately: the deck is smoother than the
     filmstrip was at the same duration because a cover now travels about
     190px on screen instead of a cover's width plus a gap, so the same time
     buys half the velocity. Lengthening it would also delay the music — the
     index, and with it the track, commits on this transition ending (see
     `commitDrag`), so a 380ms settle is 380ms between the swipe and the
     sound. Both properties share the duration so they finish together: the
     commit turns transitions off, and a half-finished opacity would jump. */
  .cover.animate {
    transition:
      transform var(--t-med) var(--ease-out),
      opacity var(--t-med) var(--ease-out);
  }

  .cover.current::after {
    opacity: 1;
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

  /* Keys come from `player/TransportButton.svelte`. */
  .transport {
    flex: none;
    display: flex;
    align-items: center;
    gap: 10px;
  }

  /* Sized by the knob rather than by the column: a gauge has a width of its
     own, unlike the slider it replaced. */
  .volume {
    flex: none;
    display: flex;
    align-items: center;
    gap: 12px;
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
