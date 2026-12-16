<script lang="ts">
  import Icon from './icons/Icon.svelte';
  import Slider from './Slider.svelte';
  import Artwork from './Artwork.svelte';
  import TransportModes from './TransportModes.svelte';
  import { player, formatTime } from './stores/player.svelte';
  import { playlist } from './stores/playlist.svelte';
  import { library } from './stores/library.svelte';
  import { ui } from './stores/ui.svelte';
  import { captureOrigin } from './shared-art';
  import { preloadArtwork } from './artwork';

  const hasTrack = $derived(player.hasTrack);
  /** Seeking needs a known length; a stream with no duration cannot be scrubbed. */
  const seekable = $derived(hasTrack && player.duration > 0);

  /** The engine knows a path, not a picture. The cover comes from the
   *  library's row for that path, or from the list the track was played from
   *  when the scanner has never seen it. */
  const artworkId = $derived(
    library.nowPlaying?.artwork_id ?? playlist.current?.artworkId ?? null
  );

  /** Artwork element, measured when the player opens so its hero can grow out
   *  of this cover rather than fading in from nowhere. */
  let artEl = $state<HTMLDivElement | undefined>();

  // Warm the large rendition of whatever is playing, so opening the player
  // finds it decoded instead of swapping up from the thumbnail mid-open.
  $effect(() => {
    preloadArtwork(artworkId, true);
  });
</script>

<footer class="bar">
  <!-- Track identity: clicking anywhere here opens the full player. -->
  <button
    class="identity"
    onclick={() => ui.openPlayer(captureOrigin(artEl))}
    disabled={!hasTrack}
  >
    <div bind:this={artEl} class="art">
      <Artwork {artworkId} size={48} fill />
    </div>
    <div class="meta">
      <span class="title truncate">{player.track?.title ?? 'Nothing playing'}</span>
      <span class="sub truncate">
        {#if player.track}
          <!-- The engine's own tags first; then the library's, for a file it
               loaded before the scanner had read it; then the list it came
               from, which is all a never-scanned file has. -->
          {player.track.artist ||
            library.nowPlaying?.artist ||
            playlist.source ||
            'Unknown artist'}
        {:else}
          Open a folder to get started
        {/if}
      </span>
    </div>
  </button>

  <!-- Transport + seek -->
  <div class="center">
    <div class="transport">
      <!-- Shuffle and repeat act on the stand-in list, not a real queue: an
           explicit, user-edited queue is still phase 6. See
           `stores/playlist.svelte.ts`. -->
      <TransportModes variant="bar" size={16} />
      <button
        class="tbtn"
        disabled={!hasTrack}
        onclick={() => playlist.previous()}
        title="Previous"
        aria-label="Previous track"
      >
        <Icon name="prev" size={19} />
      </button>
      <button
        class="tbtn primary"
        disabled={!hasTrack}
        onclick={() => player.toggle()}
        title={player.isPlaying ? 'Pause' : 'Play'}
        aria-label={player.isPlaying ? 'Pause' : 'Play'}
      >
        <Icon name={player.isPlaying ? 'pause' : 'play'} size={20} />
      </button>
      <button
        class="tbtn"
        disabled={!playlist.hasNext}
        onclick={() => playlist.next()}
        title="Next"
        aria-label="Next track"
      >
        <Icon name="next" size={19} />
      </button>
      <button
        class="tbtn small"
        disabled={!hasTrack}
        onclick={() => player.stop()}
        title="Stop"
        aria-label="Stop"
      >
        <Icon name="stop" size={16} />
      </button>
    </div>

    <div class="seek">
      <span class="time">{formatTime(player.displayPosition)}</span>
      <Slider
        value={player.progress}
        onInput={(r) => player.scrubTo(r)}
        onCommit={(r) => player.seekTo(r)}
        disabled={!seekable}
        label="Seek"
        size="sm"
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
        title={player.bitPerfect
          ? 'Bit-perfect: exclusive output at the source format with the DSP chain bypassed, as reported by the engine'
          : player.resampling
            ? `Mixed to ${player.deviceRate} Hz by the Windows mixer — shared mode is never bit-perfect`
            : player.exclusive
              ? `Exclusive output at ${player.deviceRate} Hz / ${player.deviceBits}-bit — not bit-perfect (the format or the DSP chain differs from the source)`
              : 'Source format'}
      >
        {#if player.bitPerfect}
          <span class="dot"></span>
        {/if}
        {player.formatLabel}
        {#if player.resampling}
          <span class="conv">→ {(player.deviceRate / 1000).toFixed(1)}k</span>
        {/if}
      </span>
    {/if}
    <button
      class="tbtn small"
      onclick={() => player.toggleMute()}
      title={player.muted ? 'Unmute' : 'Mute'}
      aria-label={player.muted ? 'Unmute' : 'Mute'}
    >
      <Icon name={player.muted || player.volume === 0 ? 'volumeMute' : 'volume'} size={18} />
    </button>
    <div class="vol">
      <Slider
        value={player.volume}
        onInput={(v) => player.setVolume(v)}
        label="Volume"
        size="sm"
      />
    </div>
  </div>
</footer>

<style>
  .bar {
    height: var(--nowplaying-h);
    flex: none;
    display: grid;
    grid-template-columns: minmax(180px, 1fr) minmax(320px, 2fr) minmax(180px, 1fr);
    align-items: center;
    gap: 16px;
    padding-inline: 14px;
    background: var(--bg-surface);
    border-top: 1px solid var(--border);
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

  .transport {
    display: flex;
    align-items: center;
    gap: 4px;
  }

  .tbtn {
    width: var(--ctl-size);
    height: var(--ctl-size);
    display: grid;
    place-items: center;
    border-radius: var(--ctl-radius);
    background: var(--skin-ctl-bg);
    color: var(--text-muted);
    transition:
      background var(--t-fast) var(--ease-out),
      color var(--t-fast) var(--ease-out),
      scale var(--t-fast) var(--ease-spring);
  }

  .tbtn:hover:not(:disabled) {
    background: var(--skin-ctl-bg-active);
    color: var(--text);
  }

  .tbtn:active:not(:disabled) {
    scale: var(--press-scale);
  }

  .tbtn:disabled {
    opacity: 0.35;
    cursor: default;
  }

  .tbtn.small {
    width: var(--ctl-size-sm);
    height: var(--ctl-size-sm);
  }

  .tbtn.primary {
    width: var(--ctl-size-primary);
    height: var(--ctl-size-primary);
    background: var(--text);
    color: var(--bg-base);
    box-shadow: var(--shadow-1);
  }

  .tbtn.primary:hover:not(:disabled) {
    background: var(--accent);
    color: var(--on-accent);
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

  .vol {
    display: flex;
    width: 88px;
    flex: none;
  }
</style>
