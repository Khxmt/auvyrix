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

  import { t } from '../i18n/index.svelte';
  import Icon from '../icons/Icon.svelte';
  import Artwork from '../Artwork.svelte';
  import Slider from '../Slider.svelte';
  import TransportModes from '../TransportModes.svelte';
  import TransportButton from '../player/TransportButton.svelte';
  import VolumeKnob from '../player/VolumeKnob.svelte';
  import CyclingLabel from '../player/CyclingLabel.svelte';
  import LyricsPanel from '../player/LyricsPanel.svelte';
  import LevelMeter from '../player/LevelMeter.svelte';
  import QueuePane from '../player/QueuePane.svelte';
  import CdCase from '../player/CdCase.svelte';
  import DspModal from '../dsp/DspModal.svelte';
  import Led from '../dsp/Led.svelte';
  import PulseMark from '../PulseMark.svelte';
  import { artworkUrl, preloadArtwork } from '../artwork';
  import { player, formatTime } from '../stores/player.svelte';
  import { playlist, type PlaylistItem } from '../stores/playlist.svelte';
  import { library } from '../stores/library.svelte';
  import { ui } from '../stores/ui.svelte';
  import { settings } from '../stores/settings.svelte';
  import { visualizer } from '../stores/visualizer.svelte';
  import { dsp } from '../stores/dsp.svelte';
  import { toast } from '../stores/toast.svelte';
  import { playSharedArt } from '../shared-art';
  import { displayTitle } from '../display-title';
  import TrackInfoDialog from '../player/TrackInfoDialog.svelte';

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
    playlist.current?.artwork_id ?? library.nowPlaying?.artwork_id ?? null
  );
  const artist = $derived(
    player.track?.artist || library.nowPlaying?.artist || playlist.current?.subtitle || ''
  );
  const album = $derived(player.track?.album || library.nowPlaying?.album || '');

  /** Both halves of a cycling badge in one hover, so a reader never has to
   *  wait for the phase that answers their question. */
  const sourceTitle = $derived(
    [player.codecBitrateLabel, player.sourceFormatLabel].filter(Boolean).join(' · ') ||
      t('player.sourceFormat')
  );
  const deviceTitle = $derived.by(() => {
    const device = player.deviceName;
    if (!device) return t('player.deviceHint');
    const rate = player.deviceRateLabel;
    return rate ? t('player.deviceIsAt', { device, rate }) : t('player.deviceIs', { device });
  });

  function toggleMute() {
    player.toggleMute();
    toast.info(player.muted ? t('player.muted') : t('player.volumeAt', { volume: Math.round(player.volume * 100) }));
  }

  /** The main title, without its track number: the library row’s tagged
   *  title first, then the engine’s file-name title for a file never
   *  scanned, with the leading number display-stripped either way (see
   *  `display-title.ts`). The stored title is unchanged — the tag editor
   *  below edits it, number and all. */
  const mainTitle = $derived(
    displayTitle(
      library.nowPlaying?.title || player.track?.title || '',
      library.nowPlaying?.track_no ?? null
    )
  );

  /** The ⋯ menu: view and edit the playing file’s tags and cover art.
   *
   *  The path is frozen into a plain string when the menu opens, and the
   *  callbacks passed down are these named functions — deliberately. This
   *  view re-renders on every engine tick while playing (the seek bar, the
   *  position read-out), and anything handed to the dialog as a fresh
   *  identity each tick — a live `player.track.path` getter, an inline
   *  `onClose` arrow — re-runs the dialog’s effects and tears its portal
   *  node down and back up with them, restarting its animations every tick:
   *  the modal visibly blinked at 60 Hz. Frozen path, stable functions, and
   *  the dialog has nothing left to react to while it stands open. */
  let tagEditorPath = $state<string | null>(null);

  function openTagEditor() {
    if (player.track) tagEditorPath = player.track.path;
  }

  function closeTagEditor() {
    tagEditorPath = null;
  }

  /** Playback position for the tag editor’s Lyrics “now” stamp, read on
   *  click. A named function, for the same frozen-props reason as the paths
   *  and callbacks above: the value itself changes every engine tick and
   *  must never travel down as a prop. */
  function tagEditorPosition() {
    return player.displayPosition;
  }

  function onTagsSaved(info: {
    path: string;
    deferred: boolean;
    title: string;
    artist: string;
    artwork_id: string | null;
  }) {
    library.reloadNowPlaying(info.path);
    // The queue rows copied this file's old title and cover when the list
    // was played; refresh them in Rust so what the player paints — cover
    // above all — is the edited file, not the copy.
    playlist.retitle(info.path, info.title, info.artist, info.artwork_id);
    toast.info(
      info.deferred
        ? t('player.tagsSavedLater')
        : t('player.tagsSaved')
    );
  }

  /** An auto art search already wrote its match into this file and its
   *  album mates, so there is no Save to funnel through: refresh the same
   *  two copies `onTagsSaved` does — the library row and the queue rows the
   *  deck paints its covers from. */
  function onAutoArtworkApplied(artworkId: string) {
    if (!tagEditorPath) return;
    library.reloadNowPlaying(tagEditorPath);
    playlist.retitle(
      tagEditorPath,
      library.nowPlaying?.title || player.track?.title || '',
      artist,
      artworkId
    );
  }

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
   *  the pointer with nothing drawn there.
   *
   *  The visualiser has a switch of its own for the same thing: wanting the
   *  cover gone from in front of itself says nothing about wanting it gone
   *  from in front of a picture it is not in. */
  const showDeck = $derived(
    visualizer.player ? !settings.visualizer.hide_art : !coverBg || !settings.artHideCarousel
  );

  /** The artwork as a CD case rather than a flat cover. Only what is inside a
   *  cover's box changes: the boxes, their places in the deck and the drag
   *  that moves them are the same either way. */
  const cdArt = $derived(settings.playerArt === 'cd');

  /** The shell has something behind this view, so it paints nothing itself. */
  const bare = $derived(coverBg || visualizer.player);

  let backdrop = $state<string | null>(null);

  // Only the plain wash is the player's to draw. The edge-to-edge
  // presentation reaches under the title bar and the nav rail, which are not
  // inside this view, so the shell mounts it instead
  // (`player/CoverBackdrop.svelte`); the player goes transparent and lets it
  // through.
  $effect(() => {
    const key = blending && !bare ? artworkId : null;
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
  /** The pointer that started the drag. A second finger is not part of it. */
  let pointer = -1;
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
    for (const entry of windowItems) preloadArtwork(entry.item.artwork_id, true);
  });

  function onPointerDown(e: PointerEvent) {
    if (dragging || e.button !== 0 || !player.hasTrack || closing) return;
    (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
    dragging = true;
    pointer = e.pointerId;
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
    if (!dragging || e.pointerId !== pointer) return;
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
    if (!dragging || e.pointerId !== pointer) return;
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
    // Held with anything, a key is one of the app's (`hotkeys.ts`): Shift+→
    // seeks, and must not change track on the way.
    if (e.ctrlKey || e.altKey || e.metaKey) return;
    if (e.shiftKey && e.key.startsWith('Arrow')) return;
    if (e.key === 'Escape') {
      ui.closePlayer();
    } else if ((e.key === 'l' || e.key === 'L') && player.hasTrack) {
      toggleLyrics();
    } else if ((e.key === 'q' || e.key === 'Q') && settings.playerQueuePane) {
      toggleQueue();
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

  const seekable = $derived(player.hasTrack && player.seekable);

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
  // The equaliser and the rest of the chain open as a see-through modal each,
  // over the deck rather than in it: the artwork keeps its size, and the glass
  // keeps it in sight, so reaching for a fader never costs sight of what is
  // playing. One at a time, which is why this is one value and not two flags.
  //
  // Shut by default, every time. Unlike the lyrics viewer this has no
  // "open with the player" setting: a screen that opens on a bench of faders
  // is a screen that has forgotten it is a player.
  //
  // Named functions rather than inline arrows for the reason given at the tag
  // editor above: this view re-renders on every engine tick.
  let dspModal = $state<'eq' | 'sound' | null>(null);

  function openEqualiser() {
    dspModal = 'eq';
  }

  function openSound() {
    dspModal = 'sound';
  }

  function closeDspModal() {
    dspModal = null;
  }

  // --- queue ---------------------------------------------------------------
  //
  // The queue pane lies in the band under the stage, and starts shut: a deck is
  // for the track playing, and a list of the next forty is something you ask
  // for. Offered at all only when
  // the setting says so (Look and Feel → "Queue pane"), and the key goes with
  // it — a header key that opens nothing is worse than no key.
  //
  // Not stored, like `dspModal`: whether a pane is open is where you are in a
  // session, not a preference.
  let queueOpen = $state(false);

  const queueShown = $derived(settings.playerQueuePane && queueOpen);

  /** Standing against the nav rail rather than lying under the artwork.
   *
   *  The pane is the same component either way — it measures its own box and
   *  drops columns to fit (see `player/QueuePane.svelte`) — so a placement is
   *  only ever a question of which slot renders it. */
  const queueSide = $derived(queueShown && settings.queuePanePlacement === 'side');

  function toggleQueue() {
    queueOpen = !queueOpen;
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
  class:bare
  class:closing
  role="dialog"
  aria-modal="true"
  aria-label={t('player.nowPlaying')}
  data-hotkeys
  tabindex="-1"
  onkeydown={onKeyDown}
>
  {#if backdrop}
    <div class="backdrop" aria-hidden="true">
      <img src={backdrop} alt="" />
    </div>
  {/if}

  <header class="bar">
    <button class="icon" onclick={() => ui.closePlayer()} aria-label={t('player.closePlayer')}>
      <Icon name="chevronDown" size={20} />
    </button>
    <!-- The mark again, bigger and with its bloom, because the deck is where a
         piece of hardware puts its lamp. It is the same component the title bar
         carries, breathing off the same setting, so the two can never be lit
         differently. Decorative: the source beside it is what says where you
         are. -->
    <PulseMark size={22} breathing={settings.pulseBreathing} glow />
    <p class="source truncate">{playlist.source ?? t('player.nowPlaying')}</p>
    <TransportButton
      label={lyricsOpen ? t('lyrics.hide') : t('lyrics.show')}
      active={lyricsOpen}
      disabled={!player.hasTrack}
      onclick={toggleLyrics}
    >
      <Icon name="lyrics" size={19} />
    </TransportButton>
    {#if settings.playerQueuePane}
      <!-- Enabled rather than always present: see `queueOpen` above. Not
           disabled without a track — a queue can be read, and played from,
           before anything is playing. -->
      <TransportButton
        label={queueOpen ? t('queue.hide') : t('queue.show')}
        active={queueOpen}
        onclick={toggleQueue}
      >
        <Icon name="queue" size={19} />
      </TransportButton>
    {/if}
    <!-- Off and explained, rather than gone, where it cannot run: the reason is
         on its settings page. -->
    <TransportButton
      label={!visualizer.allowed
        ? t('visualizer.unavailable')
        : visualizer.player
          ? t('visualizer.hide')
          : t('visualizer.show')}
      active={visualizer.player}
      disabled={!visualizer.allowed}
      onclick={() => settings.saveVisualizer({ player: !settings.visualizer.player })}
    >
      <Icon name="visualizer" size={19} />
    </TransportButton>
    <!-- The ⋯ menu: the playing file’s tags and cover art, in one editor. -->
    <TransportButton
      label={t('player.infoAndTags')}
      active={tagEditorPath !== null}
      disabled={!player.hasTrack}
      onclick={openTagEditor}
    >
      <Icon name="more" size={19} />
    </TransportButton>
    <!-- Not disabled without a track: the chain is a setting, and someone who
         wants to flatten an EQ before pressing play should not have to press
         play first.

         The lamp under the key is why the button is worth looking at while the
         modal is shut: an equaliser that is in the path is an equaliser that
         has taken the bit-perfect badge off, and that should be visible
         without opening anything to find out. It is set into the player's
         surface below the key rather than tucked against the glyph, because
         that is where an indicator sits on a piece of hardware — under the
         switch it reports, not on it. -->
    <div class="lamp-key">
      <TransportButton
        label={t('dsp.equaliser')}
        active={dspModal === 'eq'}
        onclick={openEqualiser}
      >
        <Icon name="equalizer" size={19} />
      </TransportButton>
      <span class="lamp">
        <Led
          on={dsp.enabled && dsp.eqEnabled}
          color={settings.led.eq}
          size={12}
          label={t('dsp.equaliser')}
          title={t('dsp.equaliser')}
        />
      </span>
    </div>
    <!-- The same lamp for the other modal, lit while anything in it is
         switched in. -->
    <div class="lamp-key">
      <TransportButton
        label={t('dsp.soundKeyLabel')}
        active={dspModal === 'sound'}
        onclick={openSound}
      >
        <Icon name="dial" size={19} />
      </TransportButton>
      <span class="lamp">
        <Led
          on={dsp.soundEngaged}
          color={settings.led.sound}
          size={12}
          label={t('dsp.sound')}
          title={t('dsp.sound')}
        />
      </span>
    </div>
  </header>

  <div
    class="stage-row"
    class:with-lyrics={lyricsOpen}
    class:with-meter={!settings.sideMeterOff}
  >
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
    aria-label={t('player.artworkHint')}
  >
    {#if playlist.current && showDeck}
      <div class="stage" style:width="{edge}px" style:height="{edge}px">
        {#each covers as cover (cover.item.path)}
          <div
            class="cover"
            class:animate
            class:current={cover.index === playlist.index}
            class:cd={cdArt}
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
            {#if cdArt}
              <CdCase
                artworkId={cover.item.artwork_id ??
                  (cover.index === playlist.index ? artworkId : null)}
                size={edge}
                open={cover.index === playlist.index}
                spinning={cover.index === playlist.index && player.isPlaying}
              />
            {:else}
              <Artwork
                artworkId={cover.item.artwork_id ??
                  (cover.index === playlist.index ? artworkId : null)}
                size={edge}
                large
                radius="var(--r-lg)"
              />
            {/if}
          </div>
        {/each}
      </div>
    {:else if showDeck && cdArt}
      <CdCase {artworkId} size={edge} open spinning={player.isPlaying} />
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

  {#if !settings.sideMeterOff}
    <div class="side-meter">
      <LevelMeter />
    </div>
  {/if}
  </div>

  {#if queueShown}
    <!-- One slot, two placements. Lying in the band it is a bounded, scrolling
         row of the column — its own scroll region, so a list never pushes the transport off the bottom of
         the window. Docked, it leaves the flow entirely and stands against the
         left edge; it stays *here* in the markup rather than at the end of the
         player because the narrow-window fallback puts it back in the flow,
         and this is the place in the column it belongs. -->
    <div class="queue-slot" class:docked={queueSide}>
      <QueuePane />
    </div>
  {/if}

  <div class="meta">
    <h1 class="truncate">{player.hasTrack ? mainTitle : t('player.nothing')}</h1>
    <p class="truncate">
      {#if player.streamNote}
        {player.streamNote}
      {:else}
        {artist || t('common.unknownArtist')}{album ? ` — ${album}` : ''}
      {/if}
    </p>
  </div>

  <div class="seek">
    <span class="time">{formatTime(player.displayPosition)}</span>
    <Slider
      value={player.progress}
      onInput={(r) => player.scrubTo(r)}
      onCommit={(r) => player.seekTo(r)}
      disabled={!seekable}
      label={t('player.seek')}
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
      label={t('player.previous')}
      disabled={!playlist.hasPrevious && player.position <= 3}
      onclick={() => playlist.previous()}
    >
      <Icon name="prev" size={22} />
    </TransportButton>
    <TransportButton
      label={player.isPlaying ? t('common.pause') : t('common.play')}
      tone="primary"
      size="xl"
      disabled={!player.hasTrack}
      onclick={() => player.toggle()}
    >
      <Icon name={player.isPlaying ? 'pause' : 'play'} size={24} />
    </TransportButton>
    <TransportButton
      label={t('player.next')}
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
      label={player.muted ? t('player.unmute') : t('player.mute')}
      size="sm"
      onclick={toggleMute}
    >
      <Icon name={player.muted || player.volume === 0 ? 'volumeMute' : 'volume'} size={18} />
    </TransportButton>
    <VolumeKnob value={player.volume} onInput={(v) => player.setVolume(v)} size={54} />
  </div>

  <div class="badges">
    {#if player.formatLabel}
      <!-- What the file is: the rate it was encoded at, then the samples
           themselves. Two facts, one badge, because the row is one line tall
           by design (see `.badges`) and a second chip per fact would push the
           bit-perfect mark off the end of it. -->
      <span class="badge" title={sourceTitle}>
        <CyclingLabel items={[player.codecBitrateLabel, player.sourceFormatLabel]} />
      </span>
    {/if}
    {#if player.deviceRate > 0}
      <!-- And what is playing it. The word stays put while the value cycles,
           so the badge still reads as a sentence in either phase: the rate the
           device was opened at, then the device that answered. -->
      <span class="badge" title={deviceTitle}>
        {t('player.device')}
        <CyclingLabel
          items={[player.deviceRateLabel, player.deviceName]}
          maxWidth="200px"
          align="start"
        />
      </span>
    {/if}
    {#if player.bitPerfect}
      <!-- Set by the engine alone: exclusive mode engaged, the DSP chain
           bypassed, and the device having accepted the source's exact rate and
           depth. The UI never derives it. -->
      <span class="badge exact"><span class="dot"></span> Bit-perfect</span>
    {:else if player.resampling}
      <span class="badge warn">{t('player.resampled')} <span class="by">{t('player.byMixer')}</span></span>
    {/if}
  </div>

  {#if tagEditorPath !== null}
    <TrackInfoDialog
      path={tagEditorPath}
      onClose={closeTagEditor}
      onSaved={onTagsSaved}
      getPosition={tagEditorPosition}
      onArtworkApplied={onAutoArtworkApplied}
    />
  {/if}

  <!-- Portalled to the body, so it has to be taken down when the player starts
       to leave rather than fading with it. -->
  {#if dspModal !== null && !closing}
    <DspModal section={dspModal} onClose={closeDspModal} />
  {/if}
</div>

<style>
  .player {
    /* The header's height, shared: the docked queue pane starts where the bar
       ends, and two numbers that have to agree should be one number. */
    --player-bar-h: 56px;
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
    height: var(--player-bar-h);
  }

  /* The keys keep their size in a narrow window and the space between them
     gives way, so the last ones are not pushed off the end of the bar. */
  @media (width < 620px) {
    .bar {
      gap: 4px;
    }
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
    position: relative;
    container: stage / inline-size;
  }

  /* The level meter, in the column the Equaliser and Sound keys end.
     Out of the flow, so the artwork stays on the centre line the title and the
     transport share, and inert, so a drag that starts on it still turns the
     covers. */
  .side-meter {
    position: absolute;
    top: 0;
    right: 0;
    bottom: 0;
    z-index: 1;
    pointer-events: none;
  }

  /* The lyrics reach the same edge, so they give the meter its column. */
  .stage-row.with-lyrics.with-meter {
    padding-right: calc(var(--ctl-size) + 12px);
  }

  /* The smallest window with the nav rail open: nothing beside the artwork to
     stand it in. */
  @container stage (width < 240px) {
    .side-meter {
      display: none;
    }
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

  /* The equaliser and sound keys and their lamps. A lamp is positioned out of flow so the
     header keeps its height whatever `--ctl-size` the skin sets: it hangs into
     the 14px gap below the bar, which is the player's own surface and is empty
     at this edge — the artwork below is centred. */
  .lamp-key {
    position: relative;
    display: grid;
    place-items: center;
    flex: none;
  }

  /* A wrapper this component owns, rather than reaching into the lamp with
     `:global`: the two rules would have equal specificity and the winner would
     come down to stylesheet order between components, which nothing here
     controls. */
  .lamp-key .lamp {
    position: absolute;
    top: calc(100% + 3px);
    left: 50%;
    translate: -50% 0;
    line-height: 0;
  }

  @keyframes queue-in {
    from {
      opacity: 0;
      translate: 0 -10px;
    }
    to {
      opacity: 1;
      translate: 0 0;
    }
  }

  /* The queue pane, in the band under the stage and above the title: a bounded
     share of the height, so the artwork keeps the room it needs to be worth
     looking at. Flex column with its own height so the virtual list inside can bound
     its viewport — a list in an unbounded box renders every row. */
  .queue-slot {
    flex: none;
    display: flex;
    flex-direction: column;
    width: 100%;
    min-height: 0;
    height: min(34vh, 320px);
    animation: queue-in var(--t-med) var(--ease-out);
  }

  /* With the queue up the stage gives ground rather than the transport: the
     covers shrink, the keys stay where the hand expects them. A docked queue
     pane is exempt — it takes width, not height, so the stage has nothing to
     give it. */
  .player:has(.queue-slot:not(.docked)) .stage-row {
    min-height: 120px;
  }

  /* The portrait placement: a column down the left edge, under the header and
     down to the player's own bottom padding.

     Its width is a custom property because two rules need the same number —
     this box and the padding that keeps the deck clear of it — and a docked
     pane whose width and whose reserved space disagree is a pane that overlaps
     the artwork or leaves a gap beside it. Clamped rather than a flat
     percentage: below ~280px the listing is down to two columns and says
     little, and past ~480px it is taking width off the thing the screen is
     for. */
  .player {
    --queue-side-w: clamp(280px, 34%, 480px);
  }

  .queue-slot.docked {
    position: absolute;
    /* Under the header, which is the one band that still spans the whole
       player, and down to the player's own bottom padding. */
    top: var(--player-bar-h);
    bottom: 26px;
    left: 0;
    width: var(--queue-side-w);
    height: auto;
    /* Above the stage: the covers sit in their own stacking context and this
       is a positioned sibling, but saying so beats leaving it to document
       order. */
    z-index: 1;
    padding-left: 12px;
    animation-name: queue-side-in;
  }

  @keyframes queue-side-in {
    from {
      opacity: 0;
      translate: -12px 0;
    }
    to {
      opacity: 1;
      translate: 0 0;
    }
  }

  /* The deck steps aside for the dock. Padding, so the centred column below is
     centred in what is left rather than in the whole player — the title, the
     seek bar and the transport stay centred on the artwork, which is what the
     eye lines them up against. Not animated: it is layout, and layout is the
     one thing WebView2 cannot animate at 60 fps (`docs/ui-skins.md`). */
  .player:has(.queue-slot.docked) {
    padding-left: calc(var(--queue-side-w) + 10px);
  }

  /* Too narrow to hold a dock and a deck at once: the pane keeps its minimum
     and the artwork would be left a strip. The band placement is the one that
     works at this width, and the pane switches to it until there is room
     again — the stored choice is untouched, exactly as reduced motion does not
     rewrite `ui.motion`. */
  @media (width < 820px) {
    .queue-slot.docked {
      position: static;
      width: 100%;
      height: min(34vh, 320px);
      padding-left: 0;
      animation-name: queue-in;
    }

    .player:has(.queue-slot.docked) {
      padding-left: 24px;
    }

    /* Back in the flow, so it wants the height the band placement gets. */
    .player:has(.queue-slot.docked) .stage-row {
      min-height: 120px;
    }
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

  /* A case is not the shape of its box and casts shadows of its own. */
  .cover.cd {
    box-shadow: none;
  }

  .cover.cd::after {
    content: none;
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
    max-width: 100%;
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
    white-space: nowrap;
    min-width: 0;
  }

  /* The verdicts keep their full width; what gives way in a narrow window is a
     device name, which ellipsizes and is in the badge's tooltip. */
  .badge.exact,
  .badge.warn {
    flex: none;
  }

  .badge.exact {
    border-color: var(--accent-soft);
    background: var(--accent-soft);
    color: var(--accent);
  }

  .badge.warn {
    gap: 0.3em;
    color: var(--warning);
  }

  @media (width < 620px) {
    .badge .by {
      display: none;
    }
  }

  .dot {
    width: 6px;
    height: 6px;
    border-radius: var(--r-full);
    background: var(--accent);
  }
</style>
