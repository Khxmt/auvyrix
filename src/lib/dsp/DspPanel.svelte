<script lang="ts">
  /** The DSP panel: the whole chain, as one surface.
   *
   *  One component rather than a settings page and a player panel, because
   *  they are the same controls and a second copy would drift. What differs
   *  is density, which `compact` sets: the player gives it the space under
   *  the artwork, Settings gives it a page.
   *
   *  The order on screen is the order in the signal path — levels and bands,
   *  then tone, then the image, then what happens between tracks — so that
   *  reading down the panel is reading the chain in `audio::dsp`. Where a
   *  stage is switched off, its controls stay live and go dim rather than
   *  disabling: turning a knob is how you find out what it does, and a
   *  control that does nothing until you find its switch teaches nothing.
   *  Moving one switches its stage on (see `stores/dsp.svelte.ts`).
   *
   *  Nothing here claims an audible result. The engine owns the chain; the
   *  one honest readout of what processing costs is the bit-perfect badge on
   *  the player, which goes out by itself when anything here is engaged.
   */

  import Icon from '../icons/Icon.svelte';
  import EqCurve from './EqCurve.svelte';
  import BandSlider from './BandSlider.svelte';
  import EqFader from './EqFader.svelte';
  import Knob from './Knob.svelte';
  import Led from './Led.svelte';
  import { settings } from '../stores/settings.svelte';
  import { player } from '../stores/player.svelte';
  import { toast } from '../stores/toast.svelte';
  import {
    BAND_FREQS,
    BAND_LABELS,
    BAND_Q,
    CROSSFADE_OPTIONS,
    EQ_MODES,
    EQ_PRESETS,
    MAX_BAND_FREQ_HZ,
    MAX_BAND_Q,
    MAX_GAIN_DB,
    MAX_REPLAY_GAIN_PREAMP_DB,
    MAX_TEMPO,
    MIN_BAND_FREQ_HZ,
    MIN_BAND_Q,
    MIN_TEMPO,
    REPLAY_GAIN_MODES,
    dsp,
    formatBandFreq,
    formatCrossfade,
    formatDb
  } from '../stores/dsp.svelte';

  interface Props {
    /** Tighter geometry, for the player's panel. */
    compact?: boolean;
  }

  let { compact = false }: Props = $props();

  const faderHeight = $derived(compact ? 108 : 148);
  const knobSize = $derived(compact ? 54 : 66);
  const ledSize = $derived(compact ? 9 : 11);

  /** How loud the curve's peak is, when that is worth saying.
   *
   *  Shown only once the boost is enough to matter: a curve peaking at +7 dB
   *  will clip a loud master, and the preamp beside it is the answer. Below
   *  that it is noise on the screen. */
  const peakWarning = $derived(dsp.enabled && dsp.eqEnabled && dsp.peakDb >= 6);

  /** What each indicator lamp reports.
   *
   *  A stage is lit when its own switch is in *and* the master switch is: a
   *  lamp beside a switch is a claim about the signal path, and a stage under
   *  a chain that is switched out is not in it. Flicking the master switch off
   *  darkens the row, which is the honest picture.
   *
   *  Crossfade is the exception, and not an inconsistency: it happens between
   *  two decoders rather than inside the sample chain — the engine asks
   *  `crossfade_frames` without consulting `enabled` — so the master switch
   *  does not take it out, and its lamp must not pretend otherwise. */
  const lamps = $derived({
    eq: dsp.enabled && dsp.eqEnabled,
    tone: dsp.enabled && dsp.toneEnabled,
    limiter: dsp.enabled && dsp.limiter,
    crossfade: dsp.crossfadeMs > 0
  });

  function bandLabel(index: number): string {
    const hz = dsp.effectiveBandFreqs[index] ?? BAND_FREQS[index] ?? 0;
    return hz >= 1000 ? `${hz / 1000} kilohertz` : `${hz} hertz`;
  }

  function resetAll() {
    dsp.resetAll();
    toast.success('Sound controls reset to defaults');
  }

  function applyPreset(name: string) {
    if (!name) return;
    dsp.applyPreset(name);
    toast.success(`Applied preset “${name}”`);
  }

  function flattenEq() {
    dsp.resetEq();
    toast.info('Equaliser flattened');
  }

  /** The band the parametric editor is placing. Panel-local selection, not a
   *  setting: which band you last touched is not worth persisting. */
  let selectedBand = $state(5);

  /** Log-scale positions for the editor sliders. Frequency and Q are both
   *  judged in octaves/ratio, so the slider travels their logarithm and a
   *  click at the left end means something at 30 Hz and at 3 kHz alike. */
  const freqRatio = $derived.by(() => {
    const hz = dsp.bandsFreqHz[selectedBand] ?? 1000;
    return Math.log(hz / MIN_BAND_FREQ_HZ) / Math.log(MAX_BAND_FREQ_HZ / MIN_BAND_FREQ_HZ);
  });
  const qRatio = $derived.by(() => {
    const q = dsp.bandsQ[selectedBand] ?? BAND_Q;
    return Math.log(q / MIN_BAND_Q) / Math.log(MAX_BAND_Q / MIN_BAND_Q);
  });

  function freqFromRatio(v: number): number {
    return MIN_BAND_FREQ_HZ * (MAX_BAND_FREQ_HZ / MIN_BAND_FREQ_HZ) ** v;
  }

  function qFromRatio(v: number): number {
    return MIN_BAND_Q * (MAX_BAND_Q / MIN_BAND_Q) ** v;
  }
</script>

<div class="dsp" class:compact>
  <header class="head">
    <div class="title">
      <Icon name="equalizer" size={17} />
      <h2>Sound</h2>
    </div>

    <span class="state" class:on={dsp.active}>
      {dsp.active ? 'In the signal path' : 'Nothing engaged'}
    </span>

    <button
      type="button"
      class="pill master"
      class:on={dsp.enabled}
      aria-pressed={dsp.enabled}
      onclick={() => dsp.setEnabled(!dsp.enabled)}
      title="Switch the whole chain in or out, without losing a setting"
    >
      {dsp.enabled ? 'On' : 'Off'}
    </button>

    <button type="button" class="ghost" onclick={resetAll}>Reset all</button>
  </header>

  <!-- --- replaygain ----------------------------------------------------- -->

  <section class="block" class:dimmed={dsp.replayGainMode === 'off'}>
    <div class="block-head">
      <span class="heading">ReplayGain</span>
      <span class="reading">
        {#if player.replayGainDb !== null}
          Applying {formatDb(player.replayGainDb)} dB
        {:else if dsp.replayGainMode !== 'off' && player.track}
          Nothing applied
        {/if}
      </span>
    </div>

    <div class="chips" role="group" aria-label="ReplayGain mode">
      {#each REPLAY_GAIN_MODES as mode (mode.id)}
        <button
          type="button"
          class="chip"
          class:on={dsp.replayGainMode === mode.id}
          aria-pressed={dsp.replayGainMode === mode.id}
          onclick={() => dsp.setReplayGainMode(mode.id)}
        >
          {mode.label}
        </button>
      {/each}
      <button
        type="button"
        class="pill"
        class:on={dsp.replayGainPreventClipping}
        aria-pressed={dsp.replayGainPreventClipping}
        onclick={() => dsp.setReplayGainPreventClipping(!dsp.replayGainPreventClipping)}
        title="Cap the gain so the file's declared peak cannot be driven past full scale"
      >
        Prevent clipping
      </button>
    </div>

    <div class="knobs">
      <Knob
        value={dsp.replayGainPreampDb}
        onInput={(v) => dsp.setReplayGainPreamp(v)}
        min={-MAX_REPLAY_GAIN_PREAMP_DB}
        max={MAX_REPLAY_GAIN_PREAMP_DB}
        center={0}
        bipolar
        step={0.5}
        size={knobSize}
        label="RG preamp"
        format={(v) => `${formatDb(v)} dB`}
        disabled={!dsp.enabled || dsp.replayGainMode === 'off'}
      />
      <p class="note">
        {#if !player.track}
          Nothing loaded. The gain a file declares — and the one the engine applies —
          will be reported here.
        {:else if player.track.replay_gain_track_db === null && player.track.replay_gain_album_db === null}
          This file carries no ReplayGain tags, so it plays at unity whatever the mode.
        {:else}
          This file declares
          {#if player.track.replay_gain_track_db !== null}
            track {formatDb(player.track.replay_gain_track_db)} dB
          {/if}
          {#if player.track.replay_gain_track_db !== null && player.track.replay_gain_album_db !== null}
            ·
          {/if}
          {#if player.track.replay_gain_album_db !== null}
            album {formatDb(player.track.replay_gain_album_db)} dB
          {/if}
          . Track evens every track out; Album keeps the balance inside a record.
        {/if}
      </p>
    </div>
  </section>

  <!-- --- equaliser ---------------------------------------------------- -->

  <section class="block">
    <div class="block-head">
      <!-- The pill carries the state for assistive technology; the lamp beside
           it is the same fact for the eye, so it is hidden from the former. -->
      <span class="switch">
        <button
          type="button"
          class="pill"
          class:on={dsp.eqEnabled}
          aria-pressed={dsp.eqEnabled}
          onclick={() => dsp.setEqEnabled(!dsp.eqEnabled)}
        >
          Equaliser
        </button>
        <Led on={lamps.eq} color={settings.led.eq} size={ledSize} title="Equaliser" />
      </span>

      <select
        class="preset"
        aria-label="Equaliser preset"
        value={dsp.preset ?? ''}
        onchange={(e) => applyPreset(e.currentTarget.value)}
      >
        {#if dsp.preset === null}
          <option value="" disabled>Custom</option>
        {/if}
        {#each EQ_PRESETS as preset (preset.name)}
          <option value={preset.name}>{preset.name}</option>
        {/each}
      </select>

      <span class="chips inline" role="group" aria-label="Equaliser mode">
        {#each EQ_MODES as mode (mode.id)}
          <button
            type="button"
            class="chip"
            class:on={dsp.eqMode === mode.id}
            aria-pressed={dsp.eqMode === mode.id}
            onclick={() => dsp.setEqMode(mode.id)}
          >
            {mode.label}
          </button>
        {/each}
      </span>

      {#if peakWarning}
        <span class="peak" title="The curve's loudest point. Pull the preamp down, or switch the limiter on, if it distorts.">
          Peak {formatDb(dsp.peakDb)} dB
        </span>
      {/if}

      <button type="button" class="ghost" onclick={flattenEq}>Flatten</button>
    </div>

    <div class="bench">
      <div class="preamp">
        <EqFader
          value={dsp.preampDb}
          onInput={(db) => dsp.setPreamp(db)}
          range={MAX_GAIN_DB}
          height={faderHeight}
          label="Preamp"
          description="Preamp"
          dimmed={!dsp.enabled || !dsp.eqEnabled}
        />
      </div>

      <div class="bands" role="group" aria-label="Equaliser bands">
        {#each BAND_LABELS as label, i (label)}
          <EqFader
            value={dsp.bands[i] ?? 0}
            color={`var(--band-${i + 1})`}
            onInput={(db) => dsp.setBand(i, db)}
            range={MAX_GAIN_DB}
            height={faderHeight}
            label={dsp.eqMode === 'parametric'
              ? formatBandFreq(dsp.effectiveBandFreqs[i] ?? 0)
              : label}
            description={bandLabel(i)}
            dimmed={!dsp.enabled || !dsp.eqEnabled}
          />
        {/each}
      </div>
    </div>

    {#if dsp.eqMode === 'parametric'}
      <div class="band-editor">
        <div class="chips" role="group" aria-label="Band to place">
          {#each BAND_LABELS as _chipLabel, i (i)}
            <button
              type="button"
              class="chip"
              class:on={selectedBand === i}
              aria-pressed={selectedBand === i}
              onclick={() => (selectedBand = i)}
            >
              {formatBandFreq(dsp.bandsFreqHz[i] ?? 0)}
            </button>
          {/each}
        </div>

        <div class="editor-row">
          <span class="editor-label">Frequency · band {selectedBand + 1}</span>
          <BandSlider
            value={freqRatio}
            onInput={(v) => dsp.setBandFreq(selectedBand, freqFromRatio(v))}
            label="Band {selectedBand + 1} frequency"
            valueText="{formatBandFreq(dsp.bandsFreqHz[selectedBand] ?? 0)} hertz"
            color={`var(--band-${selectedBand + 1})`}
            disabled={!dsp.enabled}
          />
          <span class="reading">{formatBandFreq(dsp.bandsFreqHz[selectedBand] ?? 0)} Hz</span>
        </div>

        <div class="editor-row">
          <span class="editor-label">Q</span>
          <BandSlider
            value={qRatio}
            onInput={(v) => dsp.setBandQ(selectedBand, qFromRatio(v))}
            label="Band {selectedBand + 1} Q"
            valueText="Q {(dsp.bandsQ[selectedBand] ?? BAND_Q).toFixed(2)}"
            color={`var(--band-${selectedBand + 1})`}
            disabled={!dsp.enabled}
          />
          <span class="reading">{(dsp.bandsQ[selectedBand] ?? BAND_Q).toFixed(2)}</span>
        </div>
      </div>
    {/if}

    <EqCurve
      points={dsp.curvePoints}
      height={compact ? 68 : 92}
      dimmed={!dsp.enabled || (!dsp.eqEnabled && !dsp.toneEnabled)}
      bandFreqs={dsp.effectiveBandFreqs}
      onBandGain={dsp.enabled ? (index, db) => dsp.setBand(index, db) : undefined}
    />
  </section>

  <!-- --- tone, limiter, image ------------------------------------------ -->

  <section class="block">
    <div class="block-head">
      <span class="switch">
        <button
          type="button"
          class="pill"
          class:on={dsp.toneEnabled}
          aria-pressed={dsp.toneEnabled}
          onclick={() => dsp.setToneEnabled(!dsp.toneEnabled)}
        >
          Tone
        </button>
        <Led on={lamps.tone} color={settings.led.tone} size={ledSize} title="Tone" />
      </span>
      <span class="switch">
        <button
          type="button"
          class="pill"
          class:on={dsp.limiter}
          aria-pressed={dsp.limiter}
          onclick={() => dsp.setLimiter(!dsp.limiter)}
          title="Hold the peaks under full scale. Worth switching on with a boosted curve or a widened image."
        >
          Limiter
        </button>
        <Led on={lamps.limiter} color={settings.led.limiter} size={ledSize} title="Limiter" />
      </span>
    </div>

    <div class="knobs">
      <Knob
        value={dsp.bassDb}
        onInput={(db) => dsp.setBass(db)}
        min={-MAX_GAIN_DB}
        max={MAX_GAIN_DB}
        center={0}
        bipolar
        step={0.5}
        size={knobSize}
        label="Bass"
        format={(v) => `${formatDb(v)} dB`}
        disabled={!dsp.enabled}
      />
      <Knob
        value={dsp.trebleDb}
        onInput={(db) => dsp.setTreble(db)}
        min={-MAX_GAIN_DB}
        max={MAX_GAIN_DB}
        center={0}
        bipolar
        step={0.5}
        size={knobSize}
        label="Treble"
        format={(v) => `${formatDb(v)} dB`}
        disabled={!dsp.enabled}
      />
      <Knob
        value={dsp.balance}
        onInput={(v) => dsp.setBalance(v)}
        min={-1}
        max={1}
        center={0}
        bipolar
        step={0.02}
        size={knobSize}
        label="Balance"
        format={(v) =>
          Math.abs(v) < 0.005
            ? 'Centre'
            : `${v < 0 ? 'L' : 'R'} ${Math.round(Math.abs(v) * 100)}%`}
        disabled={!dsp.enabled}
      />
      <Knob
        value={dsp.stereoExpand}
        onInput={(v) => dsp.setStereoExpand(v)}
        min={0}
        max={1}
        center={0}
        step={0.02}
        size={knobSize}
        label="Width"
        format={(v) => `${Math.round(v * 100)}%`}
        disabled={!dsp.enabled}
      />

      <div class="tempo">
        <Knob
          value={dsp.tempo}
          onInput={(v) => dsp.setTempo(v)}
          min={MIN_TEMPO}
          max={MAX_TEMPO}
          center={1}
          step={0.01}
          size={knobSize}
          label="Tempo"
          format={(v) => `${v.toFixed(2)}x`}
          disabled={!dsp.enabled}
        />
        <div class="steps">
          <button
            type="button"
            class="step"
            aria-label="Slower"
            disabled={!dsp.enabled}
            onclick={() => dsp.nudgeTempo(-0.05)}>−</button
          >
          <button
            type="button"
            class="step"
            aria-label="Faster"
            disabled={!dsp.enabled}
            onclick={() => dsp.nudgeTempo(0.05)}>+</button
          >
        </div>
      </div>
    </div>

    <p class="note">
      Tempo holds the pitch — the track is rebuilt out of its own fragments, not played
      faster. Width leaves anything centred exactly where it is.
    </p>
  </section>

  <!-- --- crossfade ------------------------------------------------------ -->

  <section class="block">
    <div class="block-head">
      <!-- Crossfade has chips rather than a switch, so its lamp sits beside the
           heading the chips belong to. Its own `aria-label`, because unlike the
           pills above there is no pressed control here saying the same thing:
           a length of "Off" is the state, but it is one chip among seven. -->
      <span class="switch">
        <span class="heading">Crossfade</span>
        <Led
          on={lamps.crossfade}
          color={settings.led.crossfade}
          size={ledSize}
          label="Crossfade"
          title="Crossfade"
        />
      </span>
      <span class="reading">{formatCrossfade(dsp.crossfadeMs)}</span>
    </div>

    <div class="chips" role="group" aria-label="Crossfade length">
      {#each CROSSFADE_OPTIONS as ms (ms)}
        <button
          type="button"
          class="chip"
          class:on={dsp.crossfadeMs === ms}
          aria-pressed={dsp.crossfadeMs === ms}
          onclick={() => dsp.setCrossfadeMs(ms)}
        >
          {formatCrossfade(ms)}
        </button>
      {/each}
    </div>

    <p class="note">
      The outgoing track fades under the incoming one on an equal-power curve, so the
      loudness holds steady across the join. Needs both tracks at one sample rate; a
      track at another rate changes over the way it does with crossfade off.
    </p>
  </section>
</div>

<style>
  .dsp {
    display: flex;
    flex-direction: column;
    gap: 14px;
  }

  .head {
    display: flex;
    align-items: center;
    gap: 10px;
  }

  .title {
    display: flex;
    align-items: center;
    gap: 8px;
    color: var(--text);
  }

  h2 {
    margin: 0;
    font-size: 15px;
    font-weight: 600;
  }

  .state {
    flex: 1;
    min-width: 0;
    font-size: 11px;
    color: var(--text-faint);
    transition: color var(--t-fast) var(--ease-out);
  }

  .state.on {
    color: var(--accent);
  }

  .block {
    display: flex;
    flex-direction: column;
    gap: 12px;
    padding: 14px;
    border: 1px solid var(--border);
    border-radius: var(--r-md);
    background: var(--bg-surface);
    box-shadow: var(--shadow-1);
    transition: opacity var(--t-fast) var(--ease-out);
  }

  /* A stage that is switched off: visibly out of the path, still usable.
     The heading only. The controls inside a block are told separately — each
     fader, knob and the curve take their own `dimmed`/`disabled` — and dimming
     the block as well multiplied the two, which took the faders past the
     opacity those components use to mean "unavailable". */
  .block.dimmed .heading {
    color: var(--text-faint);
  }

  .block-head {
    display: flex;
    align-items: center;
    gap: 12px;
    flex-wrap: wrap;
  }

  .heading {
    font-size: 12.5px;
    font-weight: 600;
    color: var(--text);
  }

  /* A switch and the lamp that reports it, as one unit: the gap between them
     is tighter than the gap between two switches, so the lamp reads as
     belonging to the control on its left rather than the one on its right. */
  .switch {
    display: inline-flex;
    align-items: center;
    gap: 7px;
  }

  .reading {
    font-size: 11.5px;
    font-variant-numeric: tabular-nums;
    color: var(--text-muted);
  }

  .peak {
    padding: 2px 8px;
    border-radius: var(--r-full);
    background: color-mix(in oklab, var(--warning) 18%, transparent);
    color: var(--warning);
    font-size: 10.5px;
    font-weight: 600;
    font-variant-numeric: tabular-nums;
  }

  /* A pill that is in or out, the same affordance the transport modes use:
     pressed is lit, unpressed is an outline. */
  .pill {
    padding: 5px 13px;
    border: 1px solid var(--border-strong);
    border-radius: var(--r-full);
    font-size: 11.5px;
    font-weight: 600;
    color: var(--text-muted);
    background: var(--skin-ctl-bg);
    transition:
      background var(--t-fast) var(--ease-out),
      border-color var(--t-fast) var(--ease-out),
      color var(--t-fast) var(--ease-out),
      scale var(--t-fast) var(--ease-spring);
  }

  .pill:hover {
    background: var(--bg-hover);
    color: var(--text);
  }

  .pill:active {
    scale: var(--press-scale);
  }

  .pill.on {
    background: var(--accent-soft);
    border-color: color-mix(in oklab, var(--accent) 55%, transparent);
    color: var(--accent);
  }

  .pill.master {
    min-width: 54px;
    text-align: center;
  }

  .ghost {
    padding: 5px 10px;
    border-radius: var(--r-sm);
    font-size: 11.5px;
    color: var(--text-faint);
    transition:
      background var(--t-fast) var(--ease-out),
      color var(--t-fast) var(--ease-out);
  }

  .ghost:hover {
    background: var(--bg-hover);
    color: var(--text);
  }

  .preset {
    appearance: none;
    padding: 5px 11px;
    border: 1px solid var(--border-strong);
    border-radius: var(--r-full);
    background: var(--bg-elevated);
    color: var(--text);
    font: inherit;
    font-size: 11.5px;
    font-weight: 600;
    cursor: pointer;
  }

  /* --- the bench of faders --- */

  .bench {
    display: flex;
    align-items: flex-start;
    gap: 12px;
    transition: opacity var(--t-fast) var(--ease-out);
  }

  /* The preamp is not a band, and the rule says so: it scales everything the
     bands then shape, and sitting it in the row would read as an eleventh
     band at some frequency below 31 Hz. */
  .preamp {
    padding-right: 12px;
    border-right: 1px solid var(--border);
  }

  .bands {
    display: flex;
    flex: 1;
    justify-content: space-between;
    gap: 2px;
    min-width: 0;
  }

  /* --- knobs --- */

  .knobs {
    display: flex;
    flex-wrap: wrap;
    align-items: flex-start;
    gap: 18px;
  }

  .tempo {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 6px;
  }

  .steps {
    display: flex;
    gap: 6px;
  }

  .step {
    width: 30px;
    height: 24px;
    border-radius: var(--r-sm);
    border: 1px solid var(--border-strong);
    background: var(--ctl-face);
    color: var(--text-muted);
    font-size: 14px;
    line-height: 1;
    transition:
      background var(--t-fast) var(--ease-out),
      color var(--t-fast) var(--ease-out),
      scale var(--t-fast) var(--ease-spring);
  }

  .step:hover:not(:disabled) {
    background: var(--bg-hover);
    color: var(--text);
  }

  .step:active:not(:disabled) {
    scale: var(--press-scale);
  }

  .step:disabled {
    opacity: 0.45;
    cursor: default;
  }

  /* --- parametric band editor --- */

  .band-editor {
    display: flex;
    flex-direction: column;
    gap: 10px;
  }

  .chips.inline {
    /* In the block head, beside the preset selector: same chips, no wrap
     * allowance needed beyond the head's own. */
    flex-wrap: nowrap;
  }

  .editor-row {
    display: flex;
    align-items: center;
    gap: 10px;
  }

  .editor-label {
    flex: 0 0 128px;
    font-size: 11.5px;
    color: var(--text-muted);
  }

  .editor-row .reading {
    flex: 0 0 64px;
    text-align: right;
  }

  /* --- chips --- */

  .chips {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }

  .chip {
    padding: 5px 12px;
    border: 1px solid var(--border);
    border-radius: var(--r-full);
    font-size: 11.5px;
    font-variant-numeric: tabular-nums;
    color: var(--text-muted);
    transition:
      background var(--t-fast) var(--ease-out),
      border-color var(--t-fast) var(--ease-out),
      color var(--t-fast) var(--ease-out),
      scale var(--t-fast) var(--ease-spring);
  }

  .chip:hover {
    background: var(--bg-hover);
    color: var(--text);
  }

  .chip:active {
    scale: var(--press-scale);
  }

  .chip.on {
    background: var(--accent-soft);
    border-color: color-mix(in oklab, var(--accent) 55%, transparent);
    color: var(--accent);
  }

  .note {
    margin: 0;
    max-width: 68ch;
    font-size: 11px;
    line-height: 1.5;
    color: var(--text-faint);
  }

  /* --- compact: the player's copy --- */

  .dsp.compact {
    gap: 10px;
  }

  .dsp.compact .block {
    padding: 11px;
    gap: 10px;
    /* Over the player's backdrop, which may be a cover: the panel carries
       its own surface rather than letting the artwork through the type. */
    background: color-mix(in oklab, var(--bg-surface) 88%, transparent);
  }

  .dsp.compact .knobs {
    gap: 12px;
  }

  .dsp.compact .note {
    display: none;
  }

  /* Narrow windows: the ten faders are the one thing here that cannot give
     ground, so the row scrolls sideways rather than squeezing the caps into
     each other. */
  @media (width < 720px) {
    .bands {
      overflow-x: auto;
      justify-content: flex-start;
      gap: 4px;
      padding-bottom: 4px;
    }
  }
</style>
