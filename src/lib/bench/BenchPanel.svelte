<script lang="ts">
  /** The phase 4 measurement harness, as a panel.
   *
   *  Phase 4's "done when" is "a 50k-track library scrolls at 60 fps", and the
   *  roadmap says the phase stays unticked until someone scrolls one and
   *  watches a frame graph. This is that, made repeatable: seed a synthetic
   *  library of a stated size, drive the list on screen at a stated velocity,
   *  and report the frame intervals as numbers rather than as an impression.
   *
   *  **Not shipped.** `App.svelte` imports this only under
   *  `import.meta.env.DEV`, behind a dynamic import, so no production bundle
   *  contains it — and the two commands it calls exist only in a
   *  `cfg(debug_assertions)` Rust build, so even a mistake here could not
   *  reach a release binary.
   *
   *  It deliberately offers no "pass" verdict of its own beyond the phase's
   *  bar: the numbers are the result, and `meetsBar` only restates the
   *  threshold the roadmap already set. */

  import { devIpc, IpcUnavailableError, type SeedReport } from '../ipc';
  import { library } from '../stores/library.svelte';
  import { ui } from '../stores/ui.svelte';
  import {
    FRAME_BUDGET_MS,
    findScrollable,
    measureScroll,
    meetsBar,
    settle,
    type ProbeResult
  } from './probe';

  /** The phase's own figure. Offered first so the measurement that gets run is
   *  the one the roadmap asks about. */
  const SIZES = [10_000, 50_000, 100_000];

  /** Scroll speeds, in pixels per second.
   *
   *  "Flick" is the one that matters: a fast drag on a touchpad moves a list
   *  several thousand pixels a second, which is where a virtualized list has
   *  to render the most new rows per frame. "Read" is a slow scroll, included
   *  because artwork has time to start loading and the bridge sees a different
   *  shape of load. */
  const SPEEDS = [
    { label: 'Read', velocity: 600 },
    { label: 'Scroll', velocity: 2_000 },
    { label: 'Flick', velocity: 6_000 }
  ];

  /** Closed until asked for. There is no on-screen affordance to open it:
   *  the panel used to hang a floating tab over the now-playing bar in every
   *  dev run, which sat on top of the one corner of the UI being worked on
   *  most of the time. The shortcut costs a line and nothing is in the way. */
  let open = $state(false);
  let size = $state(50_000);
  let busy = $state<string | null>(null);
  let seedReport = $state<SeedReport | null>(null);
  let results = $state<{ speed: string; view: string; result: ProbeResult }[]>([]);
  let note = $state<string | null>(null);

  async function seed() {
    busy = `Seeding ${size.toLocaleString()} tracks…`;
    note = null;
    try {
      seedReport = await devIpc.seedLibrary(size);
      // The browse lists are cached in the store and have no idea the database
      // changed under them; this is the same path a finished scan takes.
      library.invalidate();
      note = 'Seeded. Open Albums, Artists or Songs, then measure.';
    } catch (e) {
      note = describe(e);
    } finally {
      busy = null;
    }
  }

  async function clear() {
    busy = 'Clearing…';
    try {
      const removed = await devIpc.clearSeededLibrary();
      seedReport = null;
      results = [];
      library.invalidate();
      note = `Removed ${removed.toLocaleString()} synthetic rows.`;
    } catch (e) {
      note = describe(e);
    } finally {
      busy = null;
    }
  }

  /** Run every speed over whatever list is currently on screen. */
  async function measure() {
    const target = findScrollable(document);
    if (!target) {
      note = 'No scrollable list on screen. Open Songs, Albums, Artists or Genres first.';
      return;
    }

    note = null;
    const view = ui.view;
    for (const { label, velocity } of SPEEDS) {
      busy = `Measuring ${label} (${velocity} px/s)…`;
      // Let the panel repaint its own label before the list is hammered;
      // otherwise the first run's frames include this component's update.
      await settle(4);

      const result = await measureScroll(target, { velocity, maxSeconds: 8 });
      if (!result) {
        note = 'The list is too short to measure. Seed a library first.';
        break;
      }
      results = [...results.filter((r) => !(r.speed === label && r.view === view)), {
        speed: label,
        view,
        result
      }];
      target.scrollTop = 0;
      await settle(8);
    }
    busy = null;
  }

  /** Ctrl+Shift+B, both ways.
   *
   *  Deliberately not Escape, even to close: the Settings page listens for
   *  Escape on the same window and `preventDefault` does not stop a sibling
   *  listener, so closing this panel that way would drop out of a settings
   *  sub-page behind it at the same time. The panel's own × is the other way
   *  out. */
  function onKeyDown(e: KeyboardEvent) {
    if (!e.ctrlKey || !e.shiftKey || e.key.toLowerCase() !== 'b') return;
    open = !open;
    e.preventDefault();
  }

  function describe(e: unknown): string {
    if (e instanceof IpcUnavailableError) return 'Needs the desktop app; unavailable in a browser.';
    return String(e);
  }

  function ms(value: number): string {
    return `${value.toFixed(1)}ms`;
  }

  /** The frame graph, as an SVG polyline over the recorded intervals.
   *
   *  Capped at 240 points: a 6000 px/s run over a 4000-tile grid records a few
   *  hundred frames, and drawing every one as its own vertex makes a shape too
   *  dense to read. Taking the worst of each bucket keeps the spikes, which
   *  are the only part of the graph anyone looks at. */
  function graph(intervals: number[], width: number, height: number): string {
    const buckets = Math.min(240, intervals.length);
    if (buckets === 0) return '';
    const per = intervals.length / buckets;
    // Fixed ceiling so two runs are comparable by eye; a graph auto-scaled to
    // its own worst frame makes a clean run look as bad as a janky one.
    const ceiling = FRAME_BUDGET_MS * 4;

    const points: string[] = [];
    for (let i = 0; i < buckets; i++) {
      const slice = intervals.slice(Math.floor(i * per), Math.max(Math.floor((i + 1) * per), 1));
      const worst = slice.reduce((a, b) => Math.max(a, b), 0);
      const x = (i / Math.max(buckets - 1, 1)) * width;
      const y = height - Math.min(worst / ceiling, 1) * height;
      points.push(`${x.toFixed(1)},${y.toFixed(1)}`);
    }
    return points.join(' ');
  }
</script>

<svelte:window onkeydown={onKeyDown} />

<!-- Fixed, above everything. Nothing is rendered at all while it is closed, so
     it is out of the tab order and off the screen until Ctrl+Shift+B. -->
{#if open}
  <div class="dock">
    <section class="panel" aria-label="Phase 4 frame-rate measurement">
      <header>
        <div class="bar">
          <h2>Phase 4 — 50k at 60 fps</h2>
          <button class="close" onclick={() => (open = false)} aria-label="Close the bench panel">
            ×
          </button>
        </div>
        <p>
          rAF intervals while scrolling the list on screen. Main-thread frame
          delivery, not the compositor. Ctrl+Shift+B closes.
        </p>
      </header>

      <div class="row">
        <span class="label">Library</span>
        <div class="sizes">
          {#each SIZES as option (option)}
            <button
              class="chip"
              class:on={size === option}
              onclick={() => (size = option)}
              disabled={busy !== null}
            >
              {(option / 1000).toFixed(0)}k
            </button>
          {/each}
        </div>
      </div>

      <div class="row">
        <button class="action" onclick={seed} disabled={busy !== null}>Seed</button>
        <button class="action" onclick={clear} disabled={busy !== null}>Clear</button>
        <button class="action primary" onclick={measure} disabled={busy !== null}>
          Measure
        </button>
      </div>

      {#if busy}
        <p class="status" role="status">{busy}</p>
      {/if}
      {#if note}
        <p class="status">{note}</p>
      {/if}

      {#if seedReport}
        <p class="seeded">
          {seedReport.tracks.toLocaleString()} tracks ·
          {seedReport.albums.toLocaleString()} albums ·
          {seedReport.artists.toLocaleString()} artists ·
          {seedReport.covers.toLocaleString()} covers ·
          {seedReport.seconds.toFixed(1)}s
        </p>
      {/if}

      {#if library.stats}
        <p class="seeded">
          In the database now: {library.stats.tracks.toLocaleString()} tracks,
          {library.stats.albums.toLocaleString()} albums.
        </p>
      {/if}

      {#each results as { speed, view, result } (speed + view)}
        <article class="result" class:bad={!meetsBar(result)}>
          <h3>
            {speed} · {view}
            <span class="verdict">{meetsBar(result) ? 'meets 60 fps' : 'below 60 fps'}</span>
          </h3>
          <svg viewBox="0 0 280 38" preserveAspectRatio="none" aria-hidden="true">
            <!-- The budget line. A graph without it says nothing. -->
            <line x1="0" y1={38 - (1 / 4) * 38} x2="280" y2={38 - (1 / 4) * 38} />
            <polyline points={graph(result.intervals, 280, 38)} />
          </svg>
          <dl>
            <div><dt>fps</dt><dd>{result.fps.toFixed(1)}</dd></div>
            <div><dt>p50</dt><dd>{ms(result.p50)}</dd></div>
            <div><dt>p95</dt><dd>{ms(result.p95)}</dd></div>
            <div><dt>p99</dt><dd>{ms(result.p99)}</dd></div>
            <div><dt>worst</dt><dd>{ms(result.worst)}</dd></div>
            <div>
              <dt>dropped</dt>
              <dd>{result.dropped} ({result.droppedPercent.toFixed(1)}%)</dd>
            </div>
            <div><dt>frames</dt><dd>{result.frames}</dd></div>
            <div><dt>travel</dt><dd>{(result.pixels / 1000).toFixed(1)}k px</dd></div>
          </dl>
        </article>
      {/each}
    </section>
  </div>
{/if}

<style>
  .dock {
    position: fixed;
    right: 10px;
    bottom: calc(var(--nowplaying-h) + 10px);
    z-index: 90;
    display: flex;
    flex-direction: column;
    align-items: flex-end;
    gap: 8px;
    font-family: var(--font-mono);
    font-size: 11px;
  }

  .bar {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .close {
    margin-left: auto;
    padding: 0 4px;
    color: var(--text-faint);
    font-size: 15px;
    line-height: 1;
  }

  .close:hover {
    color: var(--text);
  }

  .panel {
    width: 312px;
    max-height: 70vh;
    overflow-y: auto;
    padding: 12px;
    border: 1px solid var(--border-strong);
    border-radius: var(--r-lg);
    background: var(--bg-elevated);
    box-shadow: var(--shadow-3);
    display: flex;
    flex-direction: column;
    gap: 9px;
  }

  h2 {
    margin: 0;
    font-family: var(--font-display);
    font-size: 13px;
    color: var(--text);
  }

  header p {
    margin: 3px 0 0;
    font-size: 10.5px;
    line-height: 1.45;
    color: var(--text-faint);
  }

  .row {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .label {
    color: var(--text-faint);
  }

  .sizes {
    display: flex;
    gap: 4px;
    margin-left: auto;
  }

  .chip,
  .action {
    padding: 4px 9px;
    border: 1px solid var(--border);
    border-radius: var(--r-sm);
    background: var(--bg-surface);
    color: var(--text-muted);
    font-family: inherit;
    font-size: inherit;
  }

  .chip.on {
    border-color: var(--accent);
    color: var(--text);
  }

  .action {
    flex: 1;
  }

  .action.primary {
    border-color: var(--accent);
    color: var(--accent);
  }

  .chip:disabled,
  .action:disabled {
    opacity: 0.45;
  }

  .status,
  .seeded {
    margin: 0;
    color: var(--text-faint);
    line-height: 1.5;
  }

  .result {
    padding: 8px;
    border: 1px solid var(--border);
    border-left: 2px solid var(--success);
    border-radius: var(--r-sm);
    background: var(--bg-surface);
  }

  .result.bad {
    border-left-color: var(--danger);
  }

  h3 {
    display: flex;
    justify-content: space-between;
    gap: 8px;
    margin: 0 0 6px;
    font-size: 11px;
    font-weight: 600;
    color: var(--text);
  }

  .verdict {
    font-weight: 400;
    color: var(--text-faint);
  }

  svg {
    display: block;
    width: 100%;
    height: 38px;
  }

  polyline {
    fill: none;
    stroke: var(--accent);
    stroke-width: 1;
    stroke-linejoin: round;
  }

  line {
    stroke: var(--border-strong);
    stroke-width: 1;
    stroke-dasharray: 2 3;
  }

  dl {
    display: grid;
    grid-template-columns: repeat(4, 1fr);
    gap: 5px 6px;
    margin: 7px 0 0;
  }

  dl div {
    display: flex;
    flex-direction: column;
  }

  dt {
    color: var(--text-faint);
    font-size: 9.5px;
  }

  dd {
    margin: 0;
    color: var(--text);
  }
</style>
