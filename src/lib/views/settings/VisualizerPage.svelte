<script lang="ts">
  /** The MilkDrop visualiser: where it shows, what it shows, what it costs.
   *
   *  The preview at the top is the real thing on the same settings, so every
   *  row under it can be judged as it is moved. It keeps to the chosen preset
   *  rather than cycling, and it is taken down while the player covers the
   *  page: nobody can see it there, and two at once is twice the work. */

  import { t } from '../../i18n/index.svelte';
  import SettingsPage from '../../settings/SettingsPage.svelte';
  import SettingRow from '../../settings/SettingRow.svelte';
  import SegmentedControl from '../../settings/SegmentedControl.svelte';
  import Select from '../../settings/Select.svelte';
  import Slider from '../../Slider.svelte';
  import TransportButton from '../../player/TransportButton.svelte';
  import Icon from '../../icons/Icon.svelte';
  import Visualizer from '../../visualizer/Visualizer.svelte';
  import { neighbour, presetOr, presets } from '../../visualizer/presets';
  import { settings } from '../../stores/settings.svelte';
  import { ui } from '../../stores/ui.svelte';
  import { visualizer, type VisualizerProblem } from '../../stores/visualizer.svelte';
  import type { VisualizerCycleId, VisualizerQualityId } from '../../ipc';

  const onOff = $derived([
    { value: 'off', label: t('common.off') },
    { value: 'on', label: t('common.on') }
  ]);

  const cycles: { value: VisualizerCycleId; label: string }[] = $derived([
    { value: 'off', label: t('viz.stay') },
    { value: 'order', label: t('viz.inOrder') },
    { value: 'random', label: t('viz.random') }
  ]);

  const qualities: { value: VisualizerQualityId; label: string }[] = $derived([
    { value: 'low', label: t('viz.low') },
    { value: 'medium', label: t('viz.medium') },
    { value: 'high', label: t('viz.high') }
  ]);

  const rates: { value: 30 | 60; label: string }[] = [
    { value: 30, label: '30' },
    { value: 60, label: '60' }
  ];

  const PROBLEMS: Record<VisualizerProblem, string> = $derived({
    unsupported:
      t('viz.unsupported'),
    lost: t('viz.lost'),
    failed: t('viz.failed')
  });

  const stored = $derived(settings.visualizer);
  const preset = $derived(presetOr(stored.preset));
  const cycling = $derived(stored.cycle !== 'off');

  function show(id: string) {
    settings.saveVisualizer({ preset: id });
  }

  /** The sliders: a key, its range, and how its value is said. */
  type RangeKey = 'cycle_seconds' | 'blend_seconds' | 'sensitivity_pct' | 'dim_pct';
  const RANGES: Record<RangeKey, { min: number; max: number; by: number; unit: string }> = {
    cycle_seconds: { min: 10, max: 300, by: 5, unit: ' s' },
    blend_seconds: { min: 0, max: 10, by: 1, unit: ' s' },
    sensitivity_pct: { min: 25, max: 300, by: 5, unit: '%' },
    dim_pct: { min: 0, max: 80, by: 5, unit: '%' }
  };

  function valueAt(key: RangeKey, ratio: number): number {
    const { min, max, by } = RANGES[key];
    return Math.min(max, min + Math.round((ratio * (max - min)) / by) * by);
  }
</script>

{#snippet range(key: RangeKey, label: string)}
  {@const { min, max, by, unit } = RANGES[key]}
  <div class="range">
    <Slider
      {label}
      value={(stored[key] - min) / (max - min)}
      step={by / (max - min)}
      onInput={(v) => settings.previewVisualizer({ [key]: valueAt(key, v) })}
      onCommit={(v) => settings.saveVisualizer({ [key]: valueAt(key, v) })}
    />
    <span class="reading">{stored[key]}{unit}</span>
  </div>
{/snippet}

<SettingsPage
  title={t('viz.title')}
  blurb={t('viz.blurb')}
>
  <div class="preview-block">
    <div class="screen">
      {#if visualizer.allowed && !ui.playerOpen}
        <Visualizer preview />
      {:else if settings.reducedMotion}
        <p>{t('viz.offMotion')}</p>
      {:else if visualizer.problem}
        <p>{PROBLEMS[visualizer.problem]}</p>
        <button type="button" class="retry" onclick={() => (visualizer.problem = null)}>
          {t('common.tryAgain')}
        </button>
      {/if}
    </div>
    <div class="caption">
      <TransportButton
        label={t('viz.previous')}
        size="sm"
        onclick={() => show(neighbour(preset.id, -1))}
      >
        <Icon name="chevronLeft" size={16} />
      </TransportButton>
      <p class="credit">
        <span class="name">{preset.title}</span>
        <span class="authors">{t('viz.by', { authors: preset.authors })}</span>
      </p>
      <TransportButton label={t('viz.next')} size="sm" onclick={() => show(neighbour(preset.id, 1))}>
        <Icon name="chevronRight" size={16} />
      </TransportButton>
    </div>
    <p class="warning">
      <Icon name="warning" size={14} />
      <span>
        {t('viz.flashing')}
      </span>
    </p>
  </div>

  <SettingRow
    label={t('viz.player')}
    description={t('viz.playerNote')}
  >
    <SegmentedControl
      label={t('viz.playerGroup')}
      value={stored.player ? 'on' : 'off'}
      options={onOff}
      onChange={(v) => settings.saveVisualizer({ player: v === 'on' })}
    />
  </SettingRow>

  <SettingRow
    label={t('viz.mini')}
    description={t('viz.miniNote')}
  >
    <SegmentedControl
      label={t('viz.miniGroup')}
      value={stored.mini ? 'on' : 'off'}
      options={onOff}
      onChange={(v) => settings.saveVisualizer({ mini: v === 'on' })}
    />
  </SettingRow>

  <SettingRow label={t('viz.preset')} description={t('viz.presetNote')}>
    <Select
      label={t('viz.preset')}
      value={preset.id}
      options={presets.map((p) => ({ value: p.id, label: p.title }))}
      onChange={show}
    />
  </SettingRow>

  <SettingRow label={t('viz.change')} description={t('viz.changeNote')}>
    <SegmentedControl
      label={t('viz.change')}
      value={stored.cycle}
      options={cycles}
      onChange={(cycle) => settings.saveVisualizer({ cycle })}
    />
  </SettingRow>

  {#if cycling}
    <SettingRow label={t('viz.time')}>
      {@render range('cycle_seconds', t('viz.time'))}
    </SettingRow>

    <SettingRow label={t('viz.withTrack')} description={t('viz.withTrackNote')}>
      <SegmentedControl
        label={t('viz.withTrackGroup')}
        value={stored.change_on_track ? 'on' : 'off'}
        options={onOff}
        onChange={(v) => settings.saveVisualizer({ change_on_track: v === 'on' })}
      />
    </SettingRow>
  {/if}

  <SettingRow label={t('viz.blend')} description={t('viz.blendNote')}>
    {@render range('blend_seconds', t('viz.blend'))}
  </SettingRow>

  <SettingRow
    label={t('viz.sensitivity')}
    description={t('viz.sensitivityNote')}
  >
    {@render range('sensitivity_pct', t('viz.sensitivity'))}
  </SettingRow>

  <SettingRow
    label={t('viz.dim')}
    description={t('viz.dimNote')}
  >
    {@render range('dim_pct', t('viz.dim'))}
  </SettingRow>

  <SettingRow
    label={t('viz.hideArt')}
    description={t('viz.hideArtNote')}
  >
    <SegmentedControl
      label={t('viz.hideArtGroup')}
      value={stored.hide_art ? 'on' : 'off'}
      options={onOff}
      onChange={(v) => settings.saveVisualizer({ hide_art: v === 'on' })}
    />
  </SettingRow>

  <SettingRow
    label={t('viz.quality')}
    description={t('viz.qualityNote')}
  >
    <SegmentedControl
      label={t('viz.qualityGroup')}
      value={stored.quality}
      options={qualities}
      onChange={(quality) => settings.saveVisualizer({ quality })}
    />
  </SettingRow>

  <SettingRow
    label={t('viz.rate')}
    description={t('viz.rateNote')}
  >
    <SegmentedControl
      label={t('viz.rateGroup')}
      value={stored.fps}
      options={rates}
      onChange={(fps) => settings.saveVisualizer({ fps })}
    />
  </SettingRow>
</SettingsPage>

<style>
  .preview-block {
    display: flex;
    flex-direction: column;
    gap: 10px;
    padding: 14px 0;
  }

  .screen {
    position: relative;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 10px;
    height: clamp(180px, 34vh, 320px);
    overflow: hidden;
    border-radius: var(--r-md);
    background: var(--bg-sunken);
    color: var(--text-muted);
    text-align: center;
  }

  .screen p {
    max-width: 44ch;
    margin: 0;
    padding: 0 16px;
  }

  .retry {
    padding: 6px 14px;
    border: 1px solid var(--border-strong);
    border-radius: var(--r-sm);
    color: var(--text);
  }

  .retry:hover {
    background: var(--bg-hover);
  }

  .caption {
    display: flex;
    align-items: center;
    gap: 12px;
  }

  .credit {
    display: flex;
    flex: 1;
    flex-direction: column;
    min-width: 0;
    margin: 0;
    text-align: center;
  }

  .name {
    font-weight: 600;
  }

  .authors {
    font-size: 11.5px;
    color: var(--text-muted);
  }

  .warning {
    display: flex;
    gap: 8px;
    margin: 0;
    font-size: 11.5px;
    color: var(--text-muted);
  }

  .warning :global(svg) {
    flex: none;
    margin-top: 1px;
  }

  .range {
    display: flex;
    align-items: center;
    gap: 12px;
    width: 230px;
  }

  .reading {
    flex: none;
    width: 46px;
    font-size: 12px;
    font-variant-numeric: tabular-nums;
    text-align: right;
    color: var(--text-muted);
  }
</style>
