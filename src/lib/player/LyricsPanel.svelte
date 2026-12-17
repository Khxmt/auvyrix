<script module lang="ts">
  import type { LyricsFetchOutcome } from '../ipc';

  /** Fetch answers for this document's life, so reopening the player (which
   *  remounts the panel) does not re-ask LRCLIB about a track it already
   *  answered for — found, not found, or rate-limited alike. Keyed by path
   *  plus whether writing into the file was asked for, since that is part
   *  of what the answer reports. */
  const fetchCache = new Map<string, LyricsFetchOutcome>();
  const fetchAttempted = new Set<string>();
</script>

<script lang="ts">
  /** The lyrics beside the player's artwork, blended into its background.
   *
   *  No panel, no card: the words sit directly on the player's own surface
   *  (the blurred cover behind it included), the way the cover art does.
   *  Rust scans the file first (embedded tag and/or `.lrc` sidecar, per the
   *  Lyrics settings) and, when that finds nothing, searches LRCLIB and
   *  writes what it finds into the file — deferred while the file plays,
   *  landed when it unloads. This component only renders lines and follows
   *  the position the engine already reports.
   *
   *  Sync: the engine publishes the heard position at ~60 Hz; between those
   *  snapshots `clock` runs forward from the last one on a frame timer, so
   *  a line (or word) changes at its stamped second rather than up to a
   *  tick late, and seeks land on the line the seek target belongs to.
   *  The active line is found by binary search over the stamps, and kept
   *  centred in the scroller while following is on. */

  import Icon from '../icons/Icon.svelte';
  import { ipc, IpcUnavailableError, type LyricsResult } from '../ipc';
  import { settings } from '../stores/settings.svelte';

  interface Props {
    /** Path of the playing track, or null when nothing is loaded. */
    path: string | null;
    /** Playback position in seconds, as the engine reports it. */
    position: number;
    /** Whether the engine is playing (advancing), as opposed to paused or
     *  held by a scrub. The clock only runs while this is true. */
    playing: boolean;
    /** Seek to a synced line's time, in seconds (the player seeks). */
    onSeek?: (seconds: number) => void;
  }

  let { path, position, playing, onSeek }: Props = $props();

  let result = $state<LyricsResult | null>(null);
  let loading = $state(false);
  let searching = $state(false);
  /** Last online outcome worth narrating (`not_found`, `rate_limited`, …). */
  let fetchStatus = $state<string | null>(null);
  let failedOutsideTauri = $state(false);
  let error = $state<string | null>(null);
  /** Key the current result belongs to, so a stale answer arriving after a
   *  track or settings change is dropped rather than painted. */
  let scannedFor: string | null = null;

  const scanKey = $derived(
    path === null
      ? null
      : `${path}|${settings.lyricsScanEmbedded}|${settings.lyricsScanSidecar}|${settings.lyricsPreferEmbedded}|${settings.lyricsAutoSearch}|${settings.lyricsEmbedFetched}`
  );

  function applyFetch(outcome: LyricsFetchOutcome) {
    if (outcome.result && outcome.result.lines.length > 0) {
      result = outcome.result;
      fetchStatus = null;
    } else {
      fetchStatus = outcome.status;
    }
  }

  $effect(() => {
    const key = scanKey;
    if (key === null || path === null) {
      result = null;
      fetchStatus = null;
      loading = false;
      searching = false;
      scannedFor = null;
      return;
    }
    // Already have this track's answer under these settings: the effect
    // re-runs on position changes through the panel's other reads, and a
    // re-scan per tick would be a file read per frame.
    if (scannedFor === key && result !== null) return;

    scannedFor = key;
    loading = true;
    searching = false;
    fetchStatus = null;
    error = null;
    failedOutsideTauri = false;
    const forPath = path;
    const autoSearch = settings.lyricsAutoSearch;
    const fetchKey = `${forPath}|${settings.lyricsEmbedFetched ? 'embed' : 'show'}`;

    void (async () => {
      let local: LyricsResult;
      try {
        local = await ipc.scanLyrics(forPath);
      } catch (e) {
        if (scannedFor !== key) return;
        result = null;
        loading = false;
        if (e instanceof IpcUnavailableError) {
          failedOutsideTauri = true;
        } else {
          error = String(e);
          console.error('lyrics_scan failed', e);
        }
        return;
      }
      if (scannedFor !== key) return;

      if (local.lines.length > 0) {
        result = local;
        loading = false;
        return;
      }
      result = local;

      if (!autoSearch) {
        loading = false;
        return;
      }
      const cached = fetchCache.get(fetchKey);
      if (cached) {
        applyFetch(cached);
        loading = false;
        return;
      }
      if (fetchAttempted.has(fetchKey)) {
        loading = false;
        return;
      }
      fetchAttempted.add(fetchKey);
      searching = true;
      try {
        const outcome = await ipc.fetchLyrics(forPath);
        fetchCache.set(fetchKey, outcome);
        if (scannedFor !== key) return;
        applyFetch(outcome);
      } catch (e) {
        if (scannedFor !== key) return;
        if (e instanceof IpcUnavailableError) {
          failedOutsideTauri = true;
        } else {
          fetchStatus = 'error';
          console.error('lyrics_fetch_and_embed failed', e);
        }
      } finally {
        if (scannedFor === key) {
          loading = false;
          searching = false;
        }
      }
    })();
  });

  // --- the sync clock -----------------------------------------------------
  //
  // Anchored to each engine snapshot and run forward between them on
  // animation frames while playing. The anchor is the engine's heard
  // position — already corrected for samples buffered in the ring — so the
  // clock never invents a position of its own; it only fills the gaps
  // between reports. Paused, scrubbing, or seeking, it sits exactly where
  // the engine (or the drag) put it.

  let clock = $state(0);

  $effect(() => {
    const anchor = position;
    const isPlaying = playing;
    clock = anchor;
    if (!isPlaying) return;
    const start = performance.now();
    let frame = 0;
    const tick = (now: number) => {
      clock = anchor + (now - start) / 1000;
      frame = requestAnimationFrame(tick);
    };
    frame = requestAnimationFrame(tick);
    return () => cancelAnimationFrame(frame);
  });

  /** Last index whose stamp is at or before the clock, or -1 before the
   *  first line. Binary search: the stamps are sorted, and this runs on
   *  every frame the clock advances. */
  function indexAt(times: (number | null | undefined)[]): number {
    let lo = 0;
    let hi = times.length;
    while (lo < hi) {
      const mid = (lo + hi) >> 1;
      const time = times[mid];
      if (time === null || time === undefined || time > clock) hi = mid;
      else lo = mid + 1;
    }
    return lo - 1;
  }

  const activeIndex = $derived.by(() => {
    if (!result?.synced) return -1;
    return indexAt(result.lines.map((l) => l.time));
  });

  /** The sung word within the active line, or -1 when it has none. */
  const activeWordIndex = $derived.by(() => {
    if (activeIndex < 0) return -1;
    const words = result?.lines[activeIndex]?.words ?? [];
    if (words.length === 0) return -1;
    return indexAt(words.map((w) => w.time));
  });

  let scroller = $state<HTMLDivElement | undefined>();

  // Keep the active line centred — scrolling this panel only, never the
  // page. Runs once per line change (the effect is keyed on the index),
  // after the frame paints, so the line's measured box is its laid-out one.
  $effect(() => {
    if (!settings.lyricsHighlight || activeIndex < 0) return;
    const index = activeIndex;
    const frame = requestAnimationFrame(() => {
      const box = scroller;
      const line = box?.querySelector<HTMLElement>(`[data-line="${index}"]`);
      if (!box || !line) return;
      const top = line.offsetTop - box.clientHeight / 2 + line.offsetHeight / 2;
      box.scrollTo({ top: Math.max(0, top), behavior: 'smooth' });
    });
    return () => cancelAnimationFrame(frame);
  });

  // --- responsive scale ---------------------------------------------------
  //
  // The panel measures its own box (bound below) and scales its type from
  // it: full size at the ~400×560 the side-by-side layout gives it, shrinking
  // as the window does — by width first (a narrow column needs smaller
  // words), and by height too (a short stacked column should not be set at
  // full size either). Floored, so the words stay readable at the smallest
  // window the player allows; the setting's size class picks the base the
  // scale multiplies.

  let boxW = $state(0);
  let boxH = $state(0);

  const scale = $derived.by(() => {
    if (boxW <= 0) return 1;
    const byWidth = Math.min(1.05, Math.max(0.55, boxW / 400));
    const byHeight =
      boxH > 0 ? 0.55 + 0.45 * Math.min(1, boxH / 560) : 1;
    return Math.min(byWidth, byHeight);
  });

  // A resize changes every line's box, so re-centre the active line at once
  // (no smooth scroll chasing a drag). Keyed on the scale alone — reading
  // `activeIndex` here would make it fire on every line change too and
  // override the smooth follow above with a jump — so the active line is
  // found in the DOM instead, inside the frame, where nothing is tracked.
  $effect(() => {
    void scale;
    if (!settings.lyricsHighlight) return;
    const frame = requestAnimationFrame(() => {
      const box = scroller;
      const line = box?.querySelector<HTMLElement>('.line.active');
      if (!box || !line) return;
      const top = line.offsetTop - box.clientHeight / 2 + line.offsetHeight / 2;
      box.scrollTo({ top: Math.max(0, top), behavior: 'instant' as ScrollBehavior });
    });
    return () => cancelAnimationFrame(frame);
  });

  /** The no-lyrics line, honest about whether looking online was tried. */
  const emptyText = $derived.by(() => {
    if (fetchStatus === 'rate_limited') {
      return 'LRCLIB is rate-limiting requests right now, and this track has no lyrics locally. Try again later.';
    }
    if (fetchStatus === 'not_found') {
      return 'No lyrics found for this track — none embedded, no .lrc beside it, and no match on LRCLIB.';
    }
    if (fetchStatus === 'error') {
      return 'The lyrics lookup failed, and this track has no lyrics locally.';
    }
    if (!settings.lyricsAutoSearch) {
      return 'No lyrics found for this track. Lyrics embedded in the file (MP3, M4A, FLAC or any other format), or a .lrc file beside it, will show here. Auto-search is off — it can be turned on in Settings › Lyrics.';
    }
    return 'No lyrics found for this track. Lyrics embedded in the file (MP3, M4A, FLAC or any other format), or a .lrc file beside it, will show here.';
  });
</script>

<aside
  class="lyrics"
  class:small={settings.lyricsFontSize === 'small'}
  class:large={settings.lyricsFontSize === 'large'}
  class:following={settings.lyricsHighlight}
  bind:clientWidth={boxW}
  bind:clientHeight={boxH}
  style:--lyrics-scale={scale}
  aria-label="Lyrics"
>
  <header class="head">
    <span class="title"><Icon name="lyrics" size={14} /> Lyrics</span>
  </header>

  <div class="scroller" bind:this={scroller}>
    {#if path === null}
      <p class="empty">Nothing is playing.</p>
    {:else if searching}
      <p class="empty">Searching LRCLIB…</p>
    {:else if loading && result === null}
      <p class="empty">Finding lyrics…</p>
    {:else if failedOutsideTauri}
      <p class="empty">Lyrics need the desktop app; they are unavailable in a browser.</p>
    {:else if error !== null}
      <p class="empty" role="alert">Lyrics could not be read: {error}</p>
    {:else if result === null || result.lines.length === 0}
      <p class="empty">{emptyText}</p>
    {:else if result.synced}
      <div class="lines synced">
        {#each result.lines as line, i (i)}
          <button
            type="button"
            class="line"
            class:active={i === activeIndex && settings.lyricsHighlight}
            class:past={settings.lyricsHighlight && activeIndex >= 0 && i < activeIndex}
            class:upcoming={settings.lyricsHighlight && i > activeIndex}
            data-line={i}
            aria-current={i === activeIndex && settings.lyricsHighlight ? 'true' : undefined}
            aria-label={line.time === null ? undefined : `Seek to ${line.text || '…'}`}
            disabled={line.time === null || onSeek === undefined}
            onclick={() => line.time !== null && onSeek?.(line.time)}
          >
            {#if line.words.length > 0}
              {#each line.words as word, w (w)}<span
                  class="word"
                  class:sung={i === activeIndex && settings.lyricsHighlight && w <= activeWordIndex}
                  >{word.text}</span
                >{/each}
            {:else}
              {line.text || '…'}
            {/if}
          </button>
        {/each}
      </div>
    {:else}
      <div class="lines plain">
        {#each result.lines as line, i (i)}
          <p class="plain-line" class:gap={line.text === ''}>{line.text || ' '}</p>
        {/each}
      </div>
    {/if}
  </div>
</aside>

<style>
  /* Blended, not boxed: no surface of its own. The panel is a column of
     words on the player's background — the blurred cover, in blend mode,
     reaches right up to the text — so there is nothing to separate it from
     the artwork beside it, and nothing modal about it. Readability over a
     busy cover comes from the backdrop scrim the player already paints and
     the soft shadow under the glyphs, not from a card behind them. */
  .lyrics {
    display: flex;
    flex-direction: column;
    min-width: 0;
    max-width: 100%;
    min-height: 0;
    height: 100%;
    /* Never a horizontal scrollbar: the column of words wraps inside the
       box it is given, however narrow the window gets. (`overflow-y` on
       the scroller alone would compute this to `auto` in the browser, so
       it is stated on both.) */
    overflow-x: hidden;
    font-size: 15px;
  }

  .head {
    flex: none;
    display: flex;
    align-items: baseline;
    gap: 10px;
    padding: 2px 4px 12px;
  }

  .title {
    display: flex;
    align-items: center;
    gap: 7px;
    font-size: 12px;
    font-weight: 600;
    letter-spacing: 0.08em;
    text-transform: uppercase;
    color: var(--text-faint);
  }

  .scroller {
    position: relative;
    flex: 1;
    min-width: 0;
    max-width: 100%;
    min-height: 0;
    overflow-y: auto;
    overflow-x: hidden;
    /* Room to centre both the first and the last line, so following never
       strands the active line against an edge — clamped so a short window
       does not spend a fifth of its height on padding. */
    padding: clamp(16px, 12vh, 96px) 8px clamp(24px, 16vh, 120px);
    scroll-padding-block: 45%;
    /* The words fade out at the top and bottom edges of the viewer and
       into it: what is below the active line dissolves toward the player
       background instead of ending at a hard edge. A mask, so it works over
       the blurred cover exactly as over the plain surface. */
    -webkit-mask-image: linear-gradient(
      to bottom,
      transparent 0,
      #000 9%,
      #000 78%,
      transparent 100%
    );
    mask-image: linear-gradient(to bottom, transparent 0, #000 9%, #000 78%, transparent 100%);
  }

  .empty {
    margin: 0;
    max-width: 38ch;
    font-size: 13.5px;
    line-height: 1.55;
    color: var(--text-muted);
    text-shadow: 0 1px 10px rgb(var(--shadow-color) / 0.5);
  }

  .lines {
    display: flex;
    flex-direction: column;
    gap: 0.4em;
    min-width: 0;
    max-width: 100%;
  }

  /* Synced lines set large in the display face, the way the cover sets the
     scale of the screen: upcoming lines sit back, sung lines further, and
     the line being sung carries full-strength text. Opacity and colour
     only — the transitions stay on the compositor. */
  .line {
    padding: 0.22em 0.4em;
    border-radius: var(--r-sm);
    background: none;
    font-family: var(--font-display);
    /* The setting picks the base size; `--lyrics-scale` (measured from the
       panel's own box) shrinks it as the window shrinks. */
    font-size: calc(23px * var(--lyrics-scale, 1));
    font-weight: 600;
    line-height: 1.32;
    text-align: left;
    color: var(--text);
    opacity: 0.85;
    min-width: 0;
    max-width: 100%;
    overflow-wrap: anywhere;
    text-shadow: 0 1px 14px rgb(var(--shadow-color) / 0.55);
    transition:
      opacity var(--t-med) var(--ease-out),
      color var(--t-med) var(--ease-out),
      background var(--t-fast) var(--ease-out);
  }

  .lyrics.small .line {
    font-size: calc(19px * var(--lyrics-scale, 1));
  }

  .lyrics.large .line {
    font-size: calc(27px * var(--lyrics-scale, 1));
  }

  .line:hover:not(:disabled) {
    background: var(--bg-hover);
  }

  .line:disabled {
    cursor: default;
  }

  /* While following, the lines below the active one fade back (and the
     sung lines above it further still), so the eye lands where the singing
     is. With following off every line reads at the base opacity above. */
  .lyrics.following .line {
    opacity: 0.5;
  }

  .lyrics.following .line.upcoming {
    opacity: 0.42;
  }

  .lyrics.following .line.past {
    opacity: 0.28;
  }

  .lyrics.following .line.active {
    opacity: 1;
    font-weight: 700;
  }

  /* Within the active line, words already sung carry full strength and the
     rest wait behind them. Outside the active line every word reads alike,
     so inactive lines stay plain text. */
  .word {
    opacity: 0.55;
    transition: opacity var(--t-fast) var(--ease-out);
  }

  .line:not(.active) .word {
    opacity: 1;
  }

  .word.sung {
    opacity: 1;
    color: var(--accent);
  }

  .plain-line {
    margin: 0;
    font-size: calc(15px * var(--lyrics-scale, 1));
    line-height: 1.6;
    color: var(--text);
    white-space: pre-wrap;
    overflow-wrap: anywhere;
    text-shadow: 0 1px 12px rgb(var(--shadow-color) / 0.5);
  }

  .lyrics.small .plain-line {
    font-size: calc(13.5px * var(--lyrics-scale, 1));
  }

  .lyrics.large .plain-line {
    font-size: calc(17px * var(--lyrics-scale, 1));
  }

  /* A blank line in the source is a verse break, kept as space. */
  .plain-line.gap {
    min-height: 0.9em;
    font-size: 0.7em;
  }
</style>
