<script lang="ts">
  /** DSP: the processing chain, with every control on it.
   *
   *  The page is the panel — see `dsp/DspPanel.svelte`, which the player
   *  renders too. What belongs here and not there is the part that is a
   *  *setting* rather than a control: the colour of the indicator lamps, what
   *  the chain costs, stated plainly, and what is not built yet.
   */

  import SettingsPage from '../../settings/SettingsPage.svelte';
  import SettingRow from '../../settings/SettingRow.svelte';
  import ColorField from '../../settings/ColorField.svelte';
  import DspPanel from '../../dsp/DspPanel.svelte';
  import Led from '../../dsp/Led.svelte';
  import { dsp } from '../../stores/dsp.svelte';
  import { player } from '../../stores/player.svelte';
  import { LED_DEFAULTS, LED_PRESETS, settings, type LedId } from '../../stores/settings.svelte';

  /** The lamps, in the order they appear on the panel — which is the order
   *  they appear in the signal path. */
  const LAMPS: { id: LedId; label: string; description: string }[] = [
    {
      id: 'eq',
      label: 'Equaliser',
      description:
        'Beside the Equaliser switch, and under the sound key on the player — the one lamp visible with the panel shut.'
    },
    { id: 'tone', label: 'Tone', description: 'Beside the Tone switch: the bass and treble shelves.' },
    { id: 'limiter', label: 'Limiter', description: 'Beside the Limiter switch.' },
    {
      id: 'crossfade',
      label: 'Crossfade',
      description:
        'Beside the Crossfade heading. Lit for any length but Off, including while the chain is switched out — a crossfade happens between two decoders, not inside the chain.'
    }
  ];

  /** Whether any lamp has been recoloured, which is when "Reset" has anything
   *  to undo. */
  const customised = $derived(LAMPS.some((lamp) => settings.ledOverride(lamp.id) !== null));
</script>

<SettingsPage
  title="DSP"
  blurb="Equaliser, tone, limiter, stereo image, tempo and crossfade. Everything here is applied inside the running stream — no restart, no reload — and anything engaged takes the signal off the bit-perfect path while it is."
  bare
>
  <DspPanel />

  <!-- Its own card, because these are labelled rows and the panel above is
       not. `SettingsPage` draws the card for a page of rows; this page is
       `bare` for the panel's sake, so the rows bring their own. -->
  <section class="card" aria-label="Indicator lamps">
    <header class="card-head">
      <h2>Indicator lamps</h2>
      <button type="button" class="ghost" disabled={!customised} onclick={() => settings.resetLeds()}>
        Reset
      </button>
    </header>

    <p class="card-blurb">
      Each lamp reports whether its stage is in the signal path. They are not
      controls — the switch beside each one is — and the colour changes nothing
      about the audio. Four colours rather than one so a lamp belongs to the
      switch beside it at a glance.
    </p>

    <div class="rows">
      {#each LAMPS as lamp (lamp.id)}
        <SettingRow label={lamp.label} description={lamp.description}>
          <div class="pick">
            <!-- Lit, whatever the stage is doing: this is a colour preview, and
                 a swatch you cannot see because the stage is switched off is no
                 use for picking a colour. -->
            <Led on={true} color={settings.led[lamp.id]} size={14} title="{lamp.label} lamp, lit" />
            <ColorField
              label="{lamp.label} lamp colour"
              value={settings.ledOverride(lamp.id)}
              presets={LED_PRESETS}
              defaultName="Default"
              defaultColor={LED_DEFAULTS[lamp.id]}
              onChange={(color) => settings.setLed(lamp.id, color)}
            />
          </div>
        </SettingRow>
      {/each}
    </div>
  </section>

  <div class="aside">
    <p>
      <strong>What it costs.</strong> A bit-perfect stream is one the engine has not
      touched: native integer samples, unity level, the device at the file's own rate and
      depth. Any stage above adds arithmetic, so the badge on the player goes out while it
      is engaged and comes back by itself when the chain is neutral again. The master
      switch is the quick way back — it leaves every setting where it is.
      {#if player.bitPerfect}
        Right now the engine reports the current stream as bit-perfect.
      {:else if dsp.active}
        Right now something here is in the path.
      {/if}
    </p>
    <p>
      <strong>Not built yet.</strong> ReplayGain, per-band frequency and Q, and dragging
      the response curve directly are all still ahead — see <code>docs/roadmap.md</code>.
      The curve under the faders is a readout, not a control.
    </p>
  </div>
</SettingsPage>

<style>
  .card {
    display: flex;
    flex-direction: column;
    padding: 12px 20px 8px;
    border: 1px solid var(--border);
    border-radius: var(--r-md);
    background: var(--bg-surface);
    box-shadow: var(--shadow-1);
  }

  .card-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
  }

  h2 {
    margin: 0;
    font-size: 13.5px;
    font-weight: 600;
  }

  .card-blurb {
    margin: 4px 0 2px;
    max-width: 66ch;
    font-size: 12px;
    line-height: 1.5;
    color: var(--text-muted);
  }

  /* The separators live on the container, as they do in `SettingsPage`: a row
     does not know whether it has a predecessor. */
  .rows {
    display: flex;
    flex-direction: column;
  }

  .rows > :global(* + *) {
    border-top: 1px solid var(--border);
  }

  .pick {
    display: flex;
    align-items: center;
    gap: 12px;
    flex-wrap: wrap;
    justify-content: flex-end;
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

  .ghost:hover:not(:disabled) {
    background: var(--bg-hover);
    color: var(--text);
  }

  .ghost:disabled {
    opacity: 0.4;
    cursor: default;
  }

  .aside {
    display: flex;
    flex-direction: column;
    gap: 10px;
    padding: 14px 16px;
    border: 1px solid var(--border);
    border-radius: var(--r-md);
    background: var(--bg-surface);
  }

  .aside p {
    margin: 0;
    max-width: 74ch;
    font-size: 12px;
    line-height: 1.55;
    color: var(--text-muted);
  }

  .aside strong {
    color: var(--text);
    font-weight: 600;
  }

  code {
    font-family: var(--font-mono);
    font-size: 11px;
    color: var(--text-faint);
  }
</style>
