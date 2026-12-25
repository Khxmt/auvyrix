<script lang="ts">
  import { t } from './i18n/index.svelte';
  import Icon from './icons/Icon.svelte';
  import Slider from './Slider.svelte';
  import Artwork from './Artwork.svelte';
  import TransportModes from './TransportModes.svelte';
  import TransportButton from './player/TransportButton.svelte';
  import VolumeKnob from './player/VolumeKnob.svelte';
  import CyclingLabel from './player/CyclingLabel.svelte';
  import { player, formatTime } from './stores/player.svelte';
  import { playlist } from './stores/playlist.svelte';
  import { library } from './stores/library.svelte';
  import { ui } from './stores/ui.svelte';
  import { settings } from './stores/settings.svelte';
  import { toast } from './stores/toast.svelte';
  import { captureOrigin } from './shared-art';
  import { artworkUrl, preloadArtwork } from './artwork';
  import { displayTitle } from './display-title';

  const hasTrack = $derived(player.hasTrack);
  const seekable = $derived(hasTrack && player.seekable);

  /** Everything the cycling badge says, in one hover — for the reader who
   *  wants the whole answer now rather than over the next ten seconds. */
  const badgeTitle = $derived.by(() => {
    const source = [player.codecBitrateLabel, player.sourceFormatLabel].filter(Boolean).join(', ');
    const device = player.deviceName;
    const rate = player.deviceRateLabel;
    const chain = player.bitPerfect
      ? t('badge.bitPerfect')
      : player.resampling
        ? t('badge.mixed', { rate: player.deviceRate })
        : player.exclusive
          ? t('badge.exclusive', { rate: player.deviceRate, bits: player.deviceBits })
          : null;
    const why = player.blockersLabel;
    return [
      source ? t('badge.source', { source }) : null,
      device ? (rate ? t('badge.outputAt', { device, rate }) : t('badge.output', { device })) : null,
      chain,
      why ? t('badge.why', { reasons: why }) : null
    ]
      .filter(Boolean)
      .join('\n');
  });

  /** "48k" / "44.1k": a whole rate without its ".0", as every other rate here
   *  is written, and because the badge has no width to spare for it. */
  const mixedRate = $derived(
    `${player.deviceRate % 1000 === 0 ? player.deviceRate / 1000 : (player.deviceRate / 1000).toFixed(1)}k`
  );

  function toggleMute() {
    player.toggleMute();
    toast.info(player.muted ? t('player.muted') : t('player.volumeAt', { volume: Math.round(player.volume * 100) }));
  }

  /** The engine knows a path, not a picture, so the cover comes from the list
   *  the track was played from, and from the library's row for that path when
   *  the list has no key for it.
   *
   *  That order is deliberate. The library's row is fetched from the engine's
   *  event, which arrives an event *after* the playlist moves, so reading it
   *  first showed the previous track's cover for the frames in between — the
   *  same flash the player's deck had. */
  const artworkId = $derived(
    playlist.current?.artwork_id ?? library.nowPlaying?.artwork_id ?? null
  );

  /** The main title, without its track number. The library row’s tagged
   *  title first — the engine reports the file name, number and all — then
   *  the engine’s own, for a file never scanned. Either way the leading
   *  track number is display-stripped (see `display-title.ts`); the stored
   *  title and the row’s track column are untouched. */
  const mainTitle = $derived(
    displayTitle(
      library.nowPlaying?.title || player.track?.title || '',
      library.nowPlaying?.track_no ?? null
    )
  );

  /** Artwork element, measured when the player opens so its hero can grow out
   *  of this cover rather than fading in from nowhere. */
  let artEl = $state<HTMLDivElement | undefined>();

  // Warm the large rendition of whatever is playing, so opening the player
  // finds it decoded instead of swapping up from the thumbnail mid-open.
  $effect(() => {
    preloadArtwork(artworkId, true);
  });

  /** Whether the cover is drawn as a disc rather than a square tile. */
  const disc = $derived(settings.footerArtDisc);

  /** Whether the cover bleeds into the bar's own background. Both settings
   *  have to agree: `blend` is whether the cover reaches a background at all,
   *  the switch is whether it reaches this one too. */
  const coverBg = $derived(settings.artBackdrop === 'blend' && settings.artCoverBg);

  let backdrop = $state<string | null>(null);

  // The 320px thumbnail, deliberately: the bar is 86px tall and the cover is
  // blurred past recognition in it, so the larger rendition would buy nothing
  // and the small one is already resolved for the thumbnail beside it.
  $effect(() => {
    const key = coverBg ? artworkId : null;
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
</script>

<footer class="bar" data-hint="playing">
  {#if backdrop}
    <div class="backdrop" aria-hidden="true">
      <img src={backdrop} alt="" />
    </div>
  {/if}

  <!-- Track identity: clicking anywhere here opens the full player. -->
  <button
    class="identity"
    onclick={() => ui.openPlayer(captureOrigin(artEl))}
    disabled={!hasTrack}
  >
    <!-- The measured element is this one, and it never turns: a shared-element
         transition reads its rect, and the bounding box of a rotating square
         grows and shrinks as it goes round. The disc inside it turns instead. -->
    <div bind:this={artEl} class="art" class:disc>
      <div class="spin" class:running={player.isPlaying}>
        <Artwork {artworkId} size={48} fill radius={disc ? '50%' : undefined} />
      </div>
    </div>
    <div class="meta">
      <span class="title truncate">{hasTrack ? mainTitle : t('player.nothingPlaying')}</span>
      <span
        class="sub truncate"
        class:failed={player.failure !== null}
        role={player.failure ? 'alert' : undefined}
        title={player.failure ? t('player.failedRetry', { failure: player.failure }) : undefined}
      >
        {#if player.streamNote}
          {player.streamNote}
        {:else if player.track}
          <!-- The engine's own tags first; then the library's, for a file it
               loaded before the scanner had read it; then the list it came
               from, which is all a never-scanned file has. -->
          {player.track.artist ||
            library.nowPlaying?.artist ||
            playlist.source ||
            t('common.unknownArtist')}
        {:else}
          {t('player.openFolder')}
        {/if}
      </span>
    </div>
  </button>

  <!-- Transport + seek -->
  <div class="center">
    <div class="transport">
      <!-- Shuffle and repeat act on the stand-in list, not a real queue: an
           explicit, user-edited queue is still phase 6. See
           `stores/playlist.svelte.ts`.
           One either side of the row, so play/pause is in the middle of the
           transport rather than one button right of centre. -->
      <span class="mode"><TransportModes show="shuffle" size={16} /></span>
      <TransportButton
        label={t('player.previous')}
        disabled={!hasTrack}
        onclick={() => playlist.previous()}
      >
        <Icon name="prev" size={19} />
      </TransportButton>
      <TransportButton
        label={player.isPlaying ? t('common.pause') : player.failure ? t('common.tryAgain') : t('common.play')}
        tone="primary"
        size="lg"
        disabled={!hasTrack}
        onclick={() => player.toggle()}
      >
        <Icon name={player.isPlaying ? 'pause' : 'play'} size={20} />
      </TransportButton>
      <TransportButton
        label={t('player.next')}
        disabled={!playlist.hasNext}
        onclick={() => playlist.next()}
      >
        <Icon name="next" size={19} />
      </TransportButton>
      <span class="mode"><TransportModes show="repeat" size={16} /></span>
    </div>

    <div class="seek">
      <span class="time">{formatTime(player.displayPosition)}</span>
      <Slider
        value={player.progress}
        onInput={(r) => player.scrubTo(r)}
        onCommit={(r) => player.seekTo(r)}
        disabled={!seekable}
        label={t('player.seek')}
        size="sm"
        variant={settings.seekStyle}
        animated={player.isPlaying}
      />
      <span class="time">{formatTime(player.duration)}</span>
    </div>
  </div>

  <!-- Format badge + volume -->
  <div class="right">
    {#if player.formatLabel}
      <span
        class="badge"
        class:bitperfect={player.bitPerfect}
        title={badgeTitle}
      >
        {#if player.bitPerfect}
          <span class="dot"></span>
        {/if}
        <!-- Three facts through one badge: the bar's right column has room for
             a chip and a volume knob, and the chip is the only place these can
             be said. The widest phrase sets its width once, so the knob beside
             it does not move as they cycle. -->
        <CyclingLabel
          items={[player.codecBitrateLabel, player.sourceFormatLabel, player.deviceName]}
          maxWidth="146px"
        />
        {#if player.resampling}
          <span class="conv">→ {mixedRate}</span>
        {/if}
      </span>
    {/if}
    <TransportButton
      label={player.muted ? t('player.unmute') : t('player.mute')}
      size="sm"
      onclick={toggleMute}
    >
      <Icon name={player.muted || player.volume === 0 ? 'volumeMute' : 'volume'} size={18} />
    </TransportButton>
    <VolumeKnob value={player.volume} onInput={(v) => player.setVolume(v)} size={34} />
  </div>
</footer>

<style>
  .bar {
    height: var(--nowplaying-h);
    flex: none;
    display: grid;
    grid-template-columns: minmax(200px, 1fr) minmax(280px, 2fr) minmax(200px, 1fr);
    align-items: center;
    gap: 16px;
    padding-inline: 14px;
    background: var(--bg-surface);
    border-top: 1px solid var(--border);
    /* The blended cover below is a negative-z child, and a negative-z child
       paints behind its parent's own background unless that parent is a
       stacking context of its own — so without this the bar's `--bg-surface`
       would cover it and nothing would ever be seen. `isolation` rather than a
       z-index, so the bar keeps its place in the shell's painting order and
       the transport's menus still open over the view above it. */
    position: relative;
    isolation: isolate;
  }

  /* The playing cover, bled into the bar.
     Blurred far past recognition on purpose: at this height `object-fit:
     cover` crops the art to a thin band across its middle, and blurring that
     band is what turns it into a gradient of the cover's own colours rather
     than a smeared picture fighting the thumbnail beside it. Scaled up
     because a 26px blur inside an 86px box samples the transparency past its
     edges and leaves a pale band along the top and bottom. */
  .backdrop {
    position: absolute;
    inset: 0;
    z-index: -1;
    overflow: hidden;
    pointer-events: none;
  }

  .backdrop img {
    width: 100%;
    height: 100%;
    object-fit: cover;
    /* Static, never animated. */
    filter: blur(26px) saturate(1.6);
    scale: 2.2;
    opacity: 0.55;
  }

  /* Back towards the surface colour, so the title, the times and the format
     badge keep their contrast over whatever happens to be playing. */
  .backdrop::after {
    content: "";
    position: absolute;
    inset: 0;
    background: linear-gradient(
      to bottom,
      color-mix(in oklab, var(--bg-surface) 72%, transparent),
      color-mix(in oklab, var(--bg-surface) 52%, transparent)
    );
  }

  .sub.failed {
    color: var(--danger);
  }

  /* --- identity --- */
  .identity {
    display: flex;
    align-items: center;
    gap: 11px;
    min-width: 0;
    padding: 6px;
    margin-inline-start: -6px;
    border-radius: var(--r-md);
    text-align: left;
    transition: background var(--t-fast) var(--ease-out);
  }

  .identity:hover:not(:disabled) {
    background: var(--bg-hover);
  }

  .identity:disabled {
    cursor: default;
  }

  .art {
    position: relative;
    width: var(--art-size-bar);
    height: var(--art-size-bar);
    flex: none;
    display: grid;
    place-items: center;
    border-radius: var(--art-radius);
    background: var(--bg-elevated);
    color: var(--text-faint);
    overflow: hidden;
    box-shadow: var(--shadow-1);
  }

  .spin {
    width: 100%;
    height: 100%;
  }

  .art.disc {
    border-radius: 50%;
  }

  /* Slow on purpose: a record turns, it does not spin. `rotate` rather than a
     transform shorthand, so it composites and so nothing else on the element
     has to be restated to animate it. */
  .art.disc .spin {
    animation: disc-turn 14s linear infinite;
    animation-play-state: paused;
  }

  /* Paused rather than removed, so the disc stops where it was and picks the
     turn back up from there instead of snapping to the top. */
  .art.disc .spin.running {
    animation-play-state: running;
  }

  @keyframes disc-turn {
    from {
      rotate: 0deg;
    }
    to {
      rotate: 360deg;
    }
  }

  /* The spindle hole, which is what makes it read as a disc rather than as a
     cover someone cropped round. It does not turn — there is nothing about a
     hole to turn — so it sits outside the turning element. */
  .art.disc::after {
    content: "";
    position: absolute;
    top: 50%;
    left: 50%;
    width: 26%;
    height: 26%;
    translate: -50% -50%;
    border-radius: 50%;
    background: var(--bg-surface);
    box-shadow: inset 0 0 0 1px var(--border-strong);
    pointer-events: none;
  }

  /* The turn is counted in seconds rather than in motion tokens — a token
     collapsed to 1ms would make it a blur, not stop it — so reduced motion is
     honoured here by hand, in both its halves. */
  @media (prefers-reduced-motion: reduce) {
    .art.disc .spin {
      animation: none;
    }
  }

  :global([data-motion="reduced"]) .art.disc .spin {
    animation: none;
  }

  .meta {
    display: flex;
    flex-direction: column;
    gap: 1px;
    min-width: 0;
  }

  .title {
    font-size: 13.5px;
    font-weight: 600;
  }

  .sub {
    font-size: 12px;
    color: var(--text-muted);
  }

  /* --- centre --- */
  .center {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 2px;
    min-width: 0;
  }

  /* Keys come from `player/TransportButton.svelte`; the gap is wide enough
     that a pressed key's shadow does not touch its neighbour. */
  .transport {
    display: flex;
    align-items: center;
    gap: 5px;
  }

  .seek {
    display: flex;
    align-items: center;
    gap: 9px;
    width: 100%;
    max-width: 560px;
  }

  .time {
    font-size: 11px;
    font-variant-numeric: tabular-nums;
    color: var(--text-faint);
    flex: none;
    width: 38px;
    text-align: center;
  }

  /* Only there to be hidden; the row lays out the key inside it. */
  .mode {
    display: contents;
  }

  /* --- right --- */
  .right {
    display: flex;
    align-items: center;
    justify-content: flex-end;
    gap: 8px;
    min-width: 0;
  }

  .badge {
    display: flex;
    align-items: center;
    gap: 5px;
    padding: 3px 8px;
    border: 1px solid var(--border-strong);
    border-radius: var(--r-xs);
    font-size: 10.5px;
    font-weight: 600;
    font-variant-numeric: tabular-nums;
    letter-spacing: 0.02em;
    color: var(--text-muted);
    white-space: nowrap;
  }

  /* The bit-perfect badge is only ever lit by the engine, never inferred. */
  .badge.bitperfect {
    border-color: var(--accent-soft);
    color: var(--accent);
  }

  /* Rate conversion is worth showing: it is the reason shared mode cannot be
     bit-perfect, and it explains a format badge that disagrees with the device. */
  .conv {
    color: var(--warning);
    font-weight: 700;
  }

  .dot {
    width: 5px;
    height: 5px;
    border-radius: 50%;
    background: var(--accent);
    box-shadow: 0 0 6px var(--accent-glow);
  }

  /* --- narrow windows ---
     The window goes down to 420px (`tauri.conf.json`) and the three columns
     above need 740. Each step gives up the least useful thing left: first the
     badge, then the seek bar's place in the middle column, then the two modes.
     All three are still on the full player, one click away on the track; the
     transport, the seek bar and the volume are never given up.
     At the end of the sheet, so these win over the rules they adjust. */
  @media (width < 740px) {
    .bar {
      grid-template-columns: minmax(0, 1fr) minmax(0, 1.6fr) auto;
      gap: 12px;
    }

    .badge {
      display: none;
    }
  }

  /* The seek bar takes a row of its own, the full width of the window. The bar
     keeps its height — the toasts are placed from the same token — so the
     cover gives up a little of its own. */
  @media (width < 620px) {
    .bar {
      grid-template-columns: minmax(0, 1fr) auto auto;
      align-content: center;
      gap: 2px 10px;
    }

    .center {
      display: contents;
    }

    .identity {
      padding-block: 0;
    }

    .art {
      width: calc(var(--art-size-bar) - 6px);
      height: calc(var(--art-size-bar) - 6px);
    }

    .seek {
      grid-row: 2;
      grid-column: 1 / -1;
      max-width: none;
    }
  }

  @media (width < 520px) {
    .mode {
      display: none;
    }
  }
</style>
