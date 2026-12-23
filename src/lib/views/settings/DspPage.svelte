<script lang="ts">
  /** DSP: the processing chain, with every control on it.
   *
   *  The page is the panel — see `dsp/DspPanel.svelte`, which the player
   *  renders too, split across two modals. What belongs here and not there is the part that is a
   *  *setting* rather than a control: the colour of the indicator lamps.
   */

  import { t, type MessageKey } from '../../i18n/index.svelte';
  import SettingsPage from '../../settings/SettingsPage.svelte';
  import SettingRow from '../../settings/SettingRow.svelte';
  import ColorField from '../../settings/ColorField.svelte';
  import DspPanel from '../../dsp/DspPanel.svelte';
  import Led from '../../dsp/Led.svelte';
  import { LED_DEFAULTS, LED_PRESETS, settings, type LedId } from '../../stores/settings.svelte';
  import { toast } from '../../stores/toast.svelte';

  /** The lamps, in the order they appear on the panel, then the one that is
   *  only on the player. */
  const LAMPS: { id: LedId; label: MessageKey; description: MessageKey }[] = [
    {
      id: 'eq',
      label: 'dsp.equaliser',
      description:
        'lamp.eq'
    },
    { id: 'tone', label: 'dsp.tone', description: 'lamp.tone' },
    { id: 'limiter', label: 'dsp.limiter', description: 'lamp.limiter' },
    {
      id: 'crossfade',
      label: 'dsp.crossfade',
      description:
        'lamp.crossfade'
    },
    {
      id: 'sound',
      label: 'lamp.soundKey',
      description:
        'lamp.sound'
    }
  ];

  /** Whether any lamp has been recoloured, which is when "Reset" has anything
   *  to undo. */
  const customised = $derived(LAMPS.some((lamp) => settings.ledOverride(lamp.id) !== null));
</script>

<SettingsPage
  title="DSP"
  blurb={t('dsp.blurb')}
  bare
>
  <DspPanel />

  <!-- Its own card, because these are labelled rows and the panel above is
       not. `SettingsPage` draws the card for a page of rows; this page is
       `bare` for the panel's sake, so the rows bring their own. -->
  <section class="card" aria-label={t('lamp.title')}>
    <header class="card-head">
      <h2>{t('lamp.title')}</h2>
      <button
        type="button"
        class="ghost"
        disabled={!customised}
        onclick={() => {
          settings.resetLeds();
          toast.success(t('lamp.resetDone'));
        }}
      >
        {t('common.reset')}
      </button>
    </header>

    <p class="card-blurb">
      {t('lamp.note')}
    </p>

    <div class="rows">
      {#each LAMPS as lamp (lamp.id)}
        <SettingRow label={t(lamp.label)} description={t(lamp.description)}>
          <div class="pick">
            <!-- Lit, whatever the stage is doing: this is a colour preview, and
                 a swatch you cannot see because the stage is switched off is no
                 use for picking a colour. -->
            <Led on={true} color={settings.led[lamp.id]} size={14} title={t('lamp.lit', { label: t(lamp.label) })} />
            <ColorField
              label={t('lamp.colour', { label: t(lamp.label) })}
              value={settings.ledOverride(lamp.id)}
              presets={LED_PRESETS}
              defaultName={t('common.default')}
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
