<script lang="ts">
  /** DSP: the processing chain, with every control on it.
   *
   *  The page is the panel — see `dsp/DspPanel.svelte`, which the player
   *  renders too, split across two modals. What belongs here and not there is the part that is a
   *  *setting* rather than a control: the colour of the indicator lamps.
   */

  import SettingsPage from '../../settings/SettingsPage.svelte';
  import SettingRow from '../../settings/SettingRow.svelte';
  import ColorField from '../../settings/ColorField.svelte';
  import DspPanel from '../../dsp/DspPanel.svelte';
  import Led from '../../dsp/Led.svelte';
  import { LED_DEFAULTS, LED_PRESETS, settings, type LedId } from '../../stores/settings.svelte';
  import { toast } from '../../stores/toast.svelte';

  /** The lamps, in the order they appear on the panel, then the one that is
   *  only on the player. */
  const LAMPS: { id: LedId; label: string; description: string }[] = [
    {
      id: 'eq',
      label: 'Equaliser',
      description:
        'Beside the Equaliser switch, and under the equaliser key on the player.'
    },
    { id: 'tone', label: 'Tone', description: 'Beside the Tone switch: the bass and treble shelves.' },
    { id: 'limiter', label: 'Limiter', description: 'Beside the Limiter switch.' },
    {
      id: 'crossfade',
      label: 'Crossfade',
      description:
        'Beside the Crossfade heading. Lit for any length but Off, including while the chain is switched out — a crossfade happens between two decoders, not inside the chain.'
    },
    {
      id: 'sound',
      label: 'Sound key',
      description:
        'Under the Sound key on the player. Lit while anything behind that key is switched in: ReplayGain, tone, limiter, balance, width, tempo or crossfade.'
    }
  ];

  /** Whether any lamp has been recoloured, which is when "Reset" has anything
   *  to undo. */
  const customised = $derived(LAMPS.some((lamp) => settings.ledOverride(lamp.id) !== null));
</script>

<SettingsPage
  title="DSP"
  blurb="ReplayGain, equaliser, tone, limiter, stereo image, tempo and crossfade. Everything here is applied inside the running stream — no restart, no reload — and anything engaged takes the signal off the bit-perfect path while it is."
  bare
>
  <DspPanel />

  <!-- Its own card, because these are labelled rows and the panel above is
       not. `SettingsPage` draws the card for a page of rows; this page is
       `bare` for the panel's sake, so the rows bring their own. -->
  <section class="card" aria-label="Indicator lamps">
    <header class="card-head">
      <h2>Indicator lamps</h2>
      <button
        type="button"
        class="ghost"
        disabled={!customised}
        onclick={() => {
          settings.resetLeds();
          toast.success('Indicator lamps reset');
        }}
      >
        Reset
      </button>
    </header>

    <p class="card-blurb">
      Each lamp reports whether what it stands beside is in the signal path. They are not
      controls — the switch beside each one is — and the colour changes nothing
      about the audio. Different colours rather than one so a lamp belongs to the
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

</style>
