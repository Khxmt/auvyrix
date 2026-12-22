<script lang="ts">
  /** The DSP panel: the whole chain, as one surface.
   *
   *  One component rather than a settings page and two player modals, because
   *  they are the same controls and a second copy would drift. What differs is
   *  how much of it is drawn, which `section` sets, and the density, which
   *  `compact` does: the player opens the equaliser and the rest as a modal
   *  each (see `DspModal.svelte`), Settings gives the whole of it a page.
   *
   *  The order on screen is by what a hand reaches for, not by the signal
   *  path: the equaliser, then one rack holding ReplayGain, tone, the limiter
   *  and the image, then what happens between tracks. ReplayGain is applied
   *  ahead of the equaliser whatever the panel's order suggests — the chain is
   *  `audio::dsp`'s to define. Where a stage is switched off, its controls
   *  stay live and go dim rather than disabling: turning a knob is how you
   *  find out what it does, and a control that does nothing until you find its
   *  switch teaches nothing. Moving one switches its stage on (see
   *  `stores/dsp.svelte.ts`).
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
  import Switch from '../Switch.svelte';
  import SegmentedControl from '../settings/SegmentedControl.svelte';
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
    /** Tighter geometry and no explanatory notes, for the player's modals. */
    compact?: boolean;
    /** Which part of the panel to draw. Settings draws all of it; the player
     *  splits it across two modals. */
    section?: 'all' | 'eq' | 'sound';
    /** Id for the heading, so a dialog around the panel can be named by it. */
    titleId?: string;
    /** Draws a close button in the header. Omit where there is nothing to
     *  close, as on the Settings page. */
    onClose?: () => void;
  }

  let { compact = false, section = 'all', titleId, onClose }: Props = $props();

  const faderHeight = $derived(compact ? 132 : 148);
  const ledSize = $derived(compact ? 9 : 11);

  /** The rack's geometry, in pixels.
   *
   *  Bass and treble stand exactly as tall as the two rows of small knobs
   *  beside them, so their dial is not a size of its own: it is whatever two
   *  small dials, the gap between them and one label block add up to.
   *  `KNOB_LABELS` is the height `Knob.svelte` puts under a dial. */
  const SMALL_KNOB = 50;
  const ROW_GAP = 14;
  const KNOB_LABELS = 39;
  const BIG_KNOB = 2 * SMALL_KNOB + ROW_GAP + KNOB_LABELS;

  let rackW = $state(0);
  /** Smaller only where the pair would not otherwise fit across the panel. */
  const bigKnob = $derived(
    rackW > 0 ? Math.max(72, Math.min(BIG_KNOB, Math.floor((rackW - 48) / 2))) : BIG_KNOB
  );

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
      <Icon name={section === 'sound' ? 'dial' : 'equalizer'} size={17} />
      <h2 id={titleId}>{section === 'eq' ? 'Equaliser' : 'Sound'}</h2>
    </div>

    <span class="state" class:on={dsp.active}>
      {dsp.active ? 'In the signal path' : 'Nothing engaged'}
    </span>

    <Switch
      checked={dsp.enabled}
      onChange={(on) => dsp.setEnabled(on)}
      label="Sound processing"
      hideLabel
      size="lg"
      title="Switch the whole chain in or out, without losing a setting"
    />

    <!-- Not on the equaliser alone, which has Flatten: a button there that also
         cleared the tempo and the crossfade would be clearing controls that are
         not on screen. -->
    {#if section !== 'eq'}
      <button
        type="button"
        class="action"
        onclick={resetAll}
        title="Put every sound control back to neutral, the equaliser included"
      >
        Reset all
      </button>
    {/if}

    {#if onClose}
      <button type="button" class="close" aria-label="Close" onclick={onClose}>
        <Icon name="close" size={17} />
      </button>
    {/if}
  </header>

  <!-- --- equaliser ---------------------------------------------------- -->

  {#if section !== 'sound'}
  <section class="block">
    <div class="block-head">
      <!-- The switch carries the state for assistive technology; the lamp beside
           it is whether the stage is in the path, which the master switch has a
           say in too. -->
      <span class="stage">
        <Switch
          checked={dsp.eqEnabled}
          onChange={(on) => dsp.setEqEnabled(on)}
          label="Equaliser"
        />
        <Led on={lamps.eq} color={settings.led.eq} size={ledSize} title="Equaliser" />
      </span>

      <span class="preset">
        <select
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
        <Icon name="chevronDown" size={14} />
      </span>

      <SegmentedControl
        glide
        value={dsp.eqMode}
        options={EQ_MODES.map((mode) => ({ value: mode.id, label: mode.label }))}
        onChange={(mode) => dsp.setEqMode(mode)}
        label="Equaliser mode"
      />

      {#if peakWarning}
        <span class="peak" title="The curve's loudest point. Pull the preamp down, or switch the limiter on, if it distorts.">
          Peak {formatDb(dsp.peakDb)} dB
        </span>
      {/if}

      <button type="button" class="action" onclick={flattenEq}>Flatten</button>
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
        <SegmentedControl
          glide
          fill
          value={selectedBand}
          options={BAND_LABELS.map((_, i) => ({
            value: i,
            label: formatBandFreq(dsp.bandsFreqHz[i] ?? 0)
          }))}
          onChange={(band) => (selectedBand = band)}
          label="Band to place"
        />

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
  {/if}

  <!-- --- replaygain, tone, limiter, image -------------------------------- -->

  {#if section !== 'eq'}
  <section class="block">
    <!-- One rack rather than a card each: ReplayGain, tone and the limiter are
         all switches over a level, and the knobs they govern are one row of
         hardware. The switches run along the top, the knobs under them. -->
    <div class="strip">
      <div class="group">
        <span class="rg" class:off={!dsp.enabled || dsp.replayGainMode === 'off'}>
          <span class="heading">ReplayGain</span>
          <span class="reading">
            {#if player.replayGainDb !== null}
              {formatDb(player.replayGainDb)} dB applied
            {:else if dsp.replayGainMode !== 'off' && player.track}
              Nothing applied
            {/if}
          </span>
        </span>

        <SegmentedControl
          glide
          value={dsp.replayGainMode}
          options={REPLAY_GAIN_MODES.map((mode) => ({ value: mode.id, label: mode.label }))}
          onChange={(mode) => dsp.setReplayGainMode(mode)}
          label="ReplayGain mode"
        />

        <Switch
          checked={dsp.replayGainPreventClipping}
          onChange={(on) => dsp.setReplayGainPreventClipping(on)}
          label="Prevent clipping"
          title="Cap the gain so the file's declared peak cannot be driven past full scale"
        />
      </div>

      <div class="group">
        <span class="stage">
          <Switch
            checked={dsp.toneEnabled}
            onChange={(on) => dsp.setToneEnabled(on)}
            label="Tone"
          />
          <Led on={lamps.tone} color={settings.led.tone} size={ledSize} title="Tone" />
        </span>
        <span class="stage">
          <Switch
            checked={dsp.limiter}
            onChange={(on) => dsp.setLimiter(on)}
            label="Limiter"
            title="Hold the peaks under full scale. Worth switching on with a boosted curve or a widened image."
          />
          <Led on={lamps.limiter} color={settings.led.limiter} size={ledSize} title="Limiter" />
        </span>
      </div>
    </div>

    <div class="rack" bind:clientWidth={rackW}>
      <div class="pair">
        <Knob
          value={dsp.bassDb}
          onInput={(db) => dsp.setBass(db)}
          min={-MAX_GAIN_DB}
          max={MAX_GAIN_DB}
          center={0}
          bipolar
          step={0.5}
          size={bigKnob}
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
          size={bigKnob}
          label="Treble"
          format={(v) => `${formatDb(v)} dB`}
          disabled={!dsp.enabled}
        />
      </div>

      <div class="small" style:--row-gap="{ROW_GAP}px">
        <Knob
          value={dsp.replayGainPreampDb}
          onInput={(v) => dsp.setReplayGainPreamp(v)}
          min={-MAX_REPLAY_GAIN_PREAMP_DB}
          max={MAX_REPLAY_GAIN_PREAMP_DB}
          center={0}
          bipolar
          step={0.5}
          size={SMALL_KNOB}
          label="RG preamp"
          format={(v) => `${formatDb(v)} dB`}
          disabled={!dsp.enabled || dsp.replayGainMode === 'off'}
        />
        <Knob
          value={dsp.balance}
          onInput={(v) => dsp.setBalance(v)}
          min={-1}
          max={1}
          center={0}
          bipolar
          step={0.02}
          size={SMALL_KNOB}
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
          size={SMALL_KNOB}
          label="Width"
          format={(v) => `${Math.round(v * 100)}%`}
          disabled={!dsp.enabled}
        />

        <!-- The steppers flank the knob instead of sitting under it, so this
             cell is no taller than the other three. -->
        <div class="tempo" style:--knob="{SMALL_KNOB}px">
          <button
            type="button"
            class="step"
            aria-label="Slower"
            disabled={!dsp.enabled}
            onclick={() => dsp.nudgeTempo(-0.05)}>−</button
          >
          <Knob
            value={dsp.tempo}
            onInput={(v) => dsp.setTempo(v)}
            min={MIN_TEMPO}
            max={MAX_TEMPO}
            center={1}
            step={0.01}
            size={SMALL_KNOB}
            label="Tempo"
            format={(v) => `${v.toFixed(2)}x`}
            disabled={!dsp.enabled}
          />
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
      {#if !player.track}
        Nothing loaded. The ReplayGain a file declares — and the one the engine applies —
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
    <p class="note">
      Tempo holds the pitch — the track is rebuilt out of its own fragments, not played
      faster. Width leaves anything centred exactly where it is.
    </p>
  </section>

  <!-- --- crossfade ------------------------------------------------------ -->

  <section class="block">
    <div class="block-head">
      <!-- Crossfade has a length rather than a switch, so its lamp sits beside
           the heading. Its own `aria-label`, because unlike the switches above
           nothing here says plainly that it is on: a length of "Off" is the
           state, but it is one option among seven. -->
      <span class="stage">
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

    <SegmentedControl
      glide
      fill
      value={dsp.crossfadeMs}
      options={CROSSFADE_OPTIONS.map((ms) => ({ value: ms, label: formatCrossfade(ms) }))}
      onChange={(ms) => dsp.setCrossfadeMs(ms)}
      label="Crossfade length"
    />

    <p class="note">
      The outgoing track fades under the incoming one on an equal-power curve, so the
      loudness holds steady across the join. Needs both tracks at one sample rate; a
      track at another rate changes over the way it does with crossfade off.
    </p>
  </section>

  <!-- --- level meter ---------------------------------------------------- -->

  <!-- Last and on its own, because it is the one thing here that is not in the
       chain: it shows the output and changes nothing in it. Neither the master
       switch nor "Reset all" touches it. -->
  <section class="block">
    <div class="block-head meter-row">
      <span class="heading">Level meter</span>
      <span class="reading">L and R lights on the player. Red means clipping.</span>
      <Switch
        checked={!settings.sideMeterOff}
        onChange={(on) => settings.setSideMeter(on)}
        label="Level meter"
        hideLabel
      />
    </div>
  </section>
  {/if}
</div>

<style>
  .dsp {
    display: flex;
    flex-direction: column;
    gap: 14px;
    /* The rack reflows on the panel's own width: Settings gives it what the
       nav rail leaves, the modal gives it a card, and the window's width says
       little about either. */
    container: dsp / inline-size;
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


  .block-head {
    display: flex;
    align-items: center;
    gap: 12px;
    flex-wrap: wrap;
  }

  .meter-row {
    flex-wrap: nowrap;
  }

  .meter-row .heading {
    flex: none;
  }

  .meter-row .reading {
    flex: 1;
    min-width: 0;
  }

  .heading {
    font-size: 12.5px;
    font-weight: 600;
    color: var(--text);
  }

  /* A switch and the lamp that reports it, as one unit: the gap between them
     is tighter than the gap between two switches, so the lamp reads as
     belonging to the control on its left rather than the one on its right. */
  .stage {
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
    padding: 4px 8px;
    border-radius: var(--r-sm);
    background: color-mix(in oklab, var(--warning) 18%, transparent);
    color: var(--warning);
    font-size: 10.5px;
    font-weight: 600;
    font-variant-numeric: tabular-nums;
  }

  /* Something done once, not a state: a quiet tile, so it does not compete
     with the switches for looking lit. */
  .action {
    height: 28px;
    padding: 0 12px;
    border-radius: var(--r-sm);
    font-size: 11.5px;
    font-weight: 600;
    color: var(--text-muted);
    background: color-mix(in oklab, var(--text) 6%, transparent);
    box-shadow: inset 0 0 0 1px var(--border);
    transition:
      background var(--t-fast) var(--ease-out),
      color var(--t-fast) var(--ease-out),
      scale var(--t-fast) var(--ease-spring);
  }

  .action:hover {
    background: color-mix(in oklab, var(--text) 12%, transparent);
    color: var(--text);
  }

  .action:active {
    scale: var(--press-scale);
  }

  .close {
    display: grid;
    place-items: center;
    flex: none;
    width: var(--ctl-size-sm);
    height: var(--ctl-size-sm);
    border-radius: var(--ctl-radius);
    color: var(--text-muted);
    transition:
      background var(--t-fast) var(--ease-out),
      color var(--t-fast) var(--ease-out);
  }

  .close:hover {
    background: var(--bg-hover);
    color: var(--text);
  }

  /* A native select, for its keyboard and its popup, with its own arrow taken
     off and the app's drawn over the space. */
  .preset {
    position: relative;
    display: inline-grid;
    align-items: center;
    color: var(--text-muted);
  }

  .preset select {
    appearance: none;
    height: 30px;
    padding: 0 30px 0 12px;
    border: 0;
    border-radius: calc(var(--r-sm) + 3px);
    background: color-mix(in oklab, var(--text) 6%, var(--bg-elevated));
    box-shadow: inset 0 0 0 1px var(--border-strong);
    color: var(--text);
    font: inherit;
    font-size: 11.5px;
    font-weight: 600;
    cursor: pointer;
  }

  .preset select:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 2px;
  }

  .preset :global(svg) {
    position: absolute;
    right: 10px;
    pointer-events: none;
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

  /* --- the rack: switches over knobs --- */

  .strip {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 10px 14px;
  }

  .group {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px 12px;
  }

  /* The name over what the engine reports applying. The box keeps two lines'
     height and the reading's width whether or not there is one, so a gain
     arriving with a track moves nothing beside or below it. */
  .rg {
    display: flex;
    flex-direction: column;
    justify-content: center;
    min-width: 88px;
    min-height: 32px;
  }

  .rg .heading,
  .rg .reading {
    line-height: 16px;
  }

  .rg .reading {
    font-size: 10.5px;
  }

  .rg .reading:empty {
    display: none;
  }

  .rg.off .heading {
    color: var(--text-faint);
  }

  .rack {
    display: flex;
    align-items: center;
    gap: 24px;
  }

  .pair {
    display: flex;
    flex: none;
    justify-content: center;
    gap: 30px;
    /* Room for the gauge, which is drawn a little outside its dial. */
    padding-inline: 9px;
  }

  .small {
    display: grid;
    flex: 1;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: var(--row-gap) 8px;
    padding-left: 16px;
    border-left: 1px solid var(--border);
  }

  .tempo {
    display: flex;
    justify-content: center;
    gap: 7px;
  }

  /* Centred on the dial, not on the dial and its label together. */
  .tempo .step {
    flex: none;
    margin-top: calc((var(--knob) - 24px) / 2);
  }

  /* Too narrow for the pair and the grid side by side: the grid goes under,
     in one row while four fit and two when they do not. */
  @container dsp (width < 640px) {
    .rack {
      flex-direction: column;
      align-items: stretch;
      gap: 14px;
    }

    .small {
      grid-template-columns: repeat(4, minmax(0, 1fr));
      padding: 14px 0 0;
      border-left: 0;
      border-top: 1px solid var(--border);
    }
  }

  @container dsp (width < 480px) {
    .small {
      grid-template-columns: repeat(2, minmax(0, 1fr));
    }
  }

  /* Settings in the smallest window with the rail open: one of everything
     across, because two no longer fit at any size worth turning. */
  @container dsp (width < 262px) {
    .pair {
      flex-wrap: wrap;
      gap: 14px;
    }

    .small {
      grid-template-columns: minmax(0, 1fr);
    }
  }

  .step {
    width: 24px;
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

  .note {
    margin: 0;
    max-width: 68ch;
    font-size: 11px;
    line-height: 1.5;
    color: var(--text-faint);
  }

  /* --- compact: the player's modals --- */

  .dsp.compact {
    gap: 10px;
  }

  /* On the modal's glass the card already carries the surface; a block only
     has to be told apart from it, so it takes far less fill than a page's. */
  .dsp.compact .block {
    padding: 11px;
    gap: 10px;
    background: color-mix(in oklab, var(--bg-surface) 45%, transparent);
    box-shadow: none;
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
