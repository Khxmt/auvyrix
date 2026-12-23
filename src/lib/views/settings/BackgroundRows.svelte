<script lang="ts">
  /** The library background's rows on the Look and Feel page. Only those of the
   *  chosen background are shown: a blur slider means nothing to a gradient. */

  import { t } from '../../i18n/index.svelte';
  import type { MessageKey } from '../../i18n/index.svelte';
  import { ipc, IpcUnavailableError } from '../../ipc';
  import type { BackgroundGradientId, BackgroundModeId, WallpaperChangeId } from '../../ipc';
  import ColorField from '../../settings/ColorField.svelte';
  import SegmentedControl from '../../settings/SegmentedControl.svelte';
  import Select from '../../settings/Select.svelte';
  import SettingRow from '../../settings/SettingRow.svelte';
  import Slider from '../../Slider.svelte';
  import { background } from '../../stores/background.svelte';
  import { ACCENT_PRESETS, settings } from '../../stores/settings.svelte';
  import { toast } from '../../stores/toast.svelte';

  const modes: { value: BackgroundModeId; label: string }[] = $derived([
    { value: 'off', label: t('common.off') },
    { value: 'gradient', label: t('look.bg.gradient') },
    { value: 'wallpaper', label: t('look.bg.wallpaper') }
  ]);

  const gradients: { value: BackgroundGradientId; label: string }[] = $derived([
    { value: 'accent', label: t('look.accent') },
    { value: 'ocean', label: t('look.bg.ocean') },
    { value: 'sunset', label: t('look.bg.sunset') },
    { value: 'forest', label: t('look.bg.forest') },
    { value: 'violet', label: t('color.violet') },
    { value: 'custom', label: t('look.bg.custom') }
  ]);

  const changes: { value: WallpaperChangeId; label: string }[] = $derived([
    { value: 'launch', label: t('look.bg.launch') },
    { value: 'hour', label: t('look.bg.hour') },
    { value: 'day', label: t('look.bg.day') },
    { value: 'manual', label: t('look.bg.manual') }
  ]);

  const stored = $derived(settings.background);

  /** The sliders, in the ranges `BackgroundSettings::sanitized` keeps to. */
  type RangeKey = 'strength_pct' | 'fade_pct' | 'blur_px';
  const RANGES: Record<RangeKey, { min: number; max: number; by: number; unit: string }> = {
    strength_pct: { min: 10, max: 60, by: 5, unit: '%' },
    fade_pct: { min: 50, max: 95, by: 5, unit: '%' },
    blur_px: { min: 0, max: 40, by: 2, unit: ' px' }
  };

  function valueAt(key: RangeKey, ratio: number): number {
    const { min, max, by } = RANGES[key];
    return Math.min(max, min + Math.round((ratio * (max - min)) / by) * by);
  }

  function openPage() {
    ipc.wallpaperOpenPage().catch((e) => {
      if (e instanceof IpcUnavailableError) return;
      toast.error(t('common.browserFailed'));
    });
  }
</script>

{#snippet range(key: RangeKey, label: MessageKey, note: MessageKey)}
  {@const { min, max, by, unit } = RANGES[key]}
  <SettingRow label={t(label)} description={t(note)}>
    <div class="range">
      <Slider
        label={t(label)}
        value={(stored[key] - min) / (max - min)}
        step={by / (max - min)}
        onInput={(v) => settings.previewBackground({ [key]: valueAt(key, v) })}
        onCommit={(v) => settings.saveBackground({ [key]: valueAt(key, v) })}
      />
      <span class="reading">{stored[key]}{unit}</span>
    </div>
  </SettingRow>
{/snippet}

<SettingRow label={t('look.bg')} description={t('look.bgNote')}>
  <SegmentedControl
    label={t('look.bg')}
    value={stored.mode}
    options={modes}
    onChange={(mode) => settings.saveBackground({ mode })}
  />
</SettingRow>

{#if stored.mode === 'gradient'}
  <SettingRow label={t('look.bg.colours')} description={t('look.bg.coloursNote')}>
    <Select
      label={t('look.bg.colours')}
      value={stored.gradient}
      options={gradients}
      onChange={(gradient) => settings.saveBackground({ gradient })}
    />
  </SettingRow>

  {#if stored.gradient === 'custom'}
    <SettingRow label={t('look.bg.first')}>
      <ColorField
        label={t('look.bg.first')}
        value={stored.color_a}
        presets={ACCENT_PRESETS}
        defaultName={t('look.accent')}
        onChange={(color_a) => settings.saveBackground({ color_a })}
      />
    </SettingRow>
    <SettingRow label={t('look.bg.second')}>
      <ColorField
        label={t('look.bg.second')}
        value={stored.color_b}
        presets={ACCENT_PRESETS}
        defaultName={t('look.accent')}
        defaultColor="var(--accent-alt)"
        onChange={(color_b) => settings.saveBackground({ color_b })}
      />
    </SettingRow>
  {/if}

  {@render range('strength_pct', 'look.bg.strength', 'look.bg.strengthNote')}
{:else if stored.mode === 'wallpaper'}
  <SettingRow label={t('look.bg.photo')} description={t('look.bg.photoNote')}>
    <div class="photo">
      <div class="credit" aria-live="polite">
        {#if background.problem}
          <span class="problem">{background.problem}</span>
        {:else if background.photo}
          <button type="button" class="title" onclick={openPage} title={t('look.bg.openPage')}>
            {background.photo.title}
          </button>
          <span>{background.photo.author} · {background.photo.license}</span>
        {:else if background.busy}
          <span>{t('common.loading')}</span>
        {/if}
      </div>
      <button
        type="button"
        class="next"
        disabled={background.busy}
        onclick={() => void background.ask(true)}
      >
        {background.busy ? t('common.loading') : t('look.bg.next')}
      </button>
    </div>
  </SettingRow>

  <SettingRow label={t('look.bg.change')} description={t('look.bg.changeNote')}>
    <Select
      label={t('look.bg.change')}
      value={stored.change}
      options={changes}
      onChange={(change) => settings.saveBackground({ change })}
    />
  </SettingRow>

  {@render range('fade_pct', 'look.bg.fade', 'look.bg.fadeNote')}
  {@render range('blur_px', 'look.bg.blur', 'look.bg.blurNote')}
{/if}

<style>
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

  .photo {
    display: flex;
    align-items: center;
    gap: 14px;
    min-width: 0;
  }

  .credit {
    display: flex;
    flex-direction: column;
    align-items: flex-end;
    gap: 2px;
    min-width: 0;
    max-width: 240px;
    font-size: 11.5px;
    text-align: right;
    color: var(--text-muted);
    overflow-wrap: anywhere;
  }

  .title {
    font-size: 12.5px;
    font-weight: 600;
    text-align: right;
    color: var(--accent);
  }

  .title:hover {
    text-decoration: underline;
  }

  .problem {
    color: var(--danger);
  }

  .next {
    flex: none;
    height: var(--ctl-size);
    padding: 0 14px;
    border: 1px solid var(--border-strong);
    border-radius: var(--r-sm);
    font-size: 12.5px;
    color: var(--text);
  }

  .next:hover:not(:disabled) {
    background: var(--bg-hover);
  }

  .next:disabled {
    opacity: 0.5;
  }
</style>
