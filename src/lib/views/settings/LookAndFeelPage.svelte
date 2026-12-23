<script lang="ts">
  /** Look and Feel: every appearance axis in one place.
   *
   *  The axes are deliberately independent — theme owns colour, skin owns form
   *  and motion, density owns scale — so every combination works and none of
   *  them needs a second stylesheet per theme. `docs/ui-skins.md` has the
   *  contract; this screen is just its controls. */

  import { t } from '../../i18n/index.svelte';
  import SettingsPage from '../../settings/SettingsPage.svelte';
  import SettingRow from '../../settings/SettingRow.svelte';
  import SegmentedControl from '../../settings/SegmentedControl.svelte';
  import SkinCard from '../../settings/SkinCard.svelte';
  import ColorField from '../../settings/ColorField.svelte';
  import PulseMark from '../../PulseMark.svelte';
  import BackgroundRows from './BackgroundRows.svelte';
  import HeroRows from './HeroRows.svelte';
  import { ACCENT_PRESETS, settings } from '../../stores/settings.svelte';
  import type {
    ArtBackdropId,
    CloseActionId,
    DensityId,
    GradientId,
    MiniModeId,
    MotionId,
    PlayerArtId,
    QueuePlacementId,
    SeekStyleId,
    SkinId,
    ThemeId,
    TransparencyId
  } from '../../stores/settings.svelte';

  const skins: { id: SkinId; name: string; blurb: string }[] = $derived([
    {
      id: 'aurora',
      name: 'Aurora',
      blurb: t('look.skin.aurora')
    },
    {
      id: 'deck',
      name: 'Deck',
      blurb: t('look.skin.deck')
    },
    {
      id: 'mono',
      name: 'Mono',
      blurb: t('look.skin.mono')
    }
  ]);

  const themes: { value: ThemeId; label: string }[] = $derived([
    { value: 'dark', label: t('theme.dark') },
    { value: 'light', label: t('theme.light') },
    { value: 'system', label: t('theme.system') }
  ]);

  const gradients: { value: GradientId; label: string }[] = $derived([
    { value: 'off', label: t('common.off') },
    { value: 'soft', label: t('look.soft') },
    { value: 'vivid', label: t('look.vivid') }
  ]);

  const densities: { value: DensityId; label: string }[] = $derived([
    { value: 'comfortable', label: t('look.comfortable') },
    { value: 'compact', label: t('look.compact') }
  ]);

  const motions: { value: MotionId; label: string }[] = $derived([
    { value: 'full', label: t('look.full') },
    { value: 'reduced', label: t('look.reduced') }
  ]);

  const transparencies: { value: TransparencyId; label: string }[] = $derived([
    { value: 'off', label: t('common.off') },
    { value: 'subtle', label: t('look.subtle') },
    { value: 'strong', label: t('look.strong') }
  ]);

  const backdrops: { value: ArtBackdropId; label: string }[] = $derived([
    { value: 'default', label: t('common.default') },
    { value: 'blend', label: t('look.blend') }
  ]);

  const playerArts: { value: PlayerArtId; label: string }[] = $derived([
    { value: 'cover', label: t('look.covers') },
    { value: 'cd', label: t('look.cdCase') }
  ]);

  const seekStyles: { value: SeekStyleId; label: string }[] = $derived([
    { value: 'default', label: t('common.default') },
    { value: 'line', label: t('look.line') },
    { value: 'pulse', label: t('look.pulse') },
    { value: 'wave', label: t('look.wave') },
    { value: 'capsule', label: t('look.capsule') },
    { value: 'segments', label: t('look.segments') }
  ]);

  const queuePlacements: { value: QueuePlacementId; label: string }[] = $derived([
    { value: 'under', label: t('look.under') },
    { value: 'side', label: t('look.side') }
  ]);

  const closeActions: { value: CloseActionId; label: string }[] = $derived([
    { value: 'tray', label: t('look.keepPlaying') },
    { value: 'quit', label: t('look.quit') }
  ]);

  /** The sizes, named as the title bar's menu names them. Reported here rather
   *  than offered: the size is chosen by opening one, which is also how you see
   *  what it looks like. */
  const MINI_LABELS: Record<MiniModeId, string> = $derived({
    'square-sm': t('look.mini.squareSm'),
    'square-md': t('look.mini.squareMd'),
    footer: t('look.mini.footer'),
    'footer-sm': t('look.mini.footerSm')
  });

  const miniModeLabel = $derived(MINI_LABELS[settings.miniMode]);

  let skinGroup: HTMLDivElement | undefined = $state();

  /** Arrow-key navigation across the skin cards, wrapping. Selection follows
   *  focus: applying a skin is instant and reversible, so there is nothing to
   *  gain from requiring a separate confirm. */
  function moveSkin(delta: number) {
    const current = skins.findIndex((s) => s.id === settings.skin);
    const next = skins[(current + delta + skins.length) % skins.length];
    if (!next) return;
    settings.setSkin(next.id);
    // The newly checked card is the only one in the tab order, so move focus.
    queueMicrotask(() => skinGroup?.querySelector<HTMLElement>('[aria-checked="true"]')?.focus());
  }

  /** What the compositor granted, not what was asked for.
   *
   *  Mica needs Windows 11 and Acrylic needs 1809, so the request can be
   *  refused outright. Reporting the request instead would be the appearance
   *  equivalent of a bit-perfect badge the engine never set. */
  const effectStatus = $derived.by(() => {
    if (settings.transparency === 'off') return t('look.effect.opaque');
    const applied = settings.effect?.applied ?? null;
    // Null before the first answer has landed, which is a different thing from
    // a refusal and must not be reported as one.
    if (settings.effect === null) return t('look.effect.asking');
    if (applied === null) return t('look.effect.none');
    const names: Record<string, string> = {
      mica: t('look.effect.mica'),
      acrylic: t('look.effect.acrylic'),
      blur: t('look.effect.blur')
    };
    return names[applied] ?? applied;
  });
</script>

<SettingsPage
  title={t('look.title')}
  blurb={t('look.blurb')}
>
  <SettingRow
    label={t('look.skin')}
    description={t('look.skinNote')}
    stacked
  >
    <div class="skins" role="radiogroup" aria-label={t('look.skinGroup')} bind:this={skinGroup}>
      {#each skins as skin (skin.id)}
        <SkinCard
          id={skin.id}
          name={skin.name}
          blurb={skin.blurb}
          selected={settings.skin === skin.id}
          density={settings.density}
          onSelect={(id) => settings.setSkin(id)}
          onNavigate={moveSkin}
        />
      {/each}
    </div>
  </SettingRow>

  <SettingRow label={t('look.theme')} description={t('look.themeNote')}>
    <SegmentedControl
      label={t('look.theme')}
      value={settings.theme}
      options={themes}
      onChange={(v) => settings.setTheme(v)}
    />
  </SettingRow>

  <SettingRow
    label={t('look.accent')}
    description={t('look.accentNote')}
  >
    <ColorField
      label={t('look.accentColour')}
      value={settings.accent}
      presets={ACCENT_PRESETS}
      onChange={(accent) => settings.setAccent(accent)}
    />
  </SettingRow>

  <SettingRow
    label={t('look.icons')}
    description={t('look.iconsNote')}
  >
    <SegmentedControl
      label={t('look.icons')}
      value={settings.iconColors ? 'on' : 'off'}
      options={[
        { value: 'off', label: t('common.off') },
        { value: 'on', label: t('common.on') }
      ]}
      onChange={(v) => settings.setIconColors(v === 'on')}
    />
  </SettingRow>

  <SettingRow
    label={t('look.breathing')}
    description={t('look.breathingNote')}
  >
    <!-- The mark itself beside the switch, lit from the same `pulseBreathing`
         the title bar reads: this is the one control on the screen whose effect
         you otherwise have to look away from the screen to see, and under
         reduced motion the preview shows the still accent the switch cannot
         override. -->
    <div class="preview">
      <PulseMark size={22} breathing={settings.pulseBreathing} />
      <SegmentedControl
        label={t('look.breathing')}
        value={settings.pulseBreathOff ? 'off' : 'on'}
        options={[
          { value: 'off', label: t('common.off') },
          { value: 'on', label: t('common.on') }
        ]}
        onChange={(v) => settings.setPulseBreathing(v === 'on')}
      />
    </div>
  </SettingRow>

  <SettingRow
    label={t('look.gradients')}
    description={t('look.gradientsNote')}
  >
    <SegmentedControl
      label={t('look.gradients')}
      value={settings.gradient}
      options={gradients}
      onChange={(v) => settings.setGradient(v)}
    />
  </SettingRow>

  <BackgroundRows />

  <HeroRows />

  <SettingRow label={t('look.density')} description={t('look.densityNote')}>
    <SegmentedControl
      label={t('look.density')}
      value={settings.density}
      options={densities}
      onChange={(v) => settings.setDensity(v)}
    />
  </SettingRow>

  <SettingRow
    label={t('look.motion')}
    description={t('look.motionNote')}
  >
    <SegmentedControl
      label={t('look.motion')}
      value={settings.motion}
      options={motions}
      onChange={(v) => settings.setMotion(v)}
    />
  </SettingRow>

  <SettingRow
    label={t('look.transparency')}
    description={t('look.transparencyNote')}
  >
    <SegmentedControl
      label={t('look.transparency')}
      value={settings.transparency}
      options={transparencies}
      onChange={(v) => settings.setTransparency(v)}
    />
  </SettingRow>

  <SettingRow label={t('look.effect')} description={t('look.effectNote')}>
    <span class="readout">{effectStatus}</span>
  </SettingRow>

  <SettingRow
    label={t('look.art')}
    description={t('look.artNote')}
  >
    <SegmentedControl
      label={t('look.artGroup')}
      value={settings.artBackdrop}
      options={backdrops}
      onChange={(v) => settings.setArtBackdrop(v)}
    />
  </SettingRow>

  <SettingRow
    label={t('look.playerArt')}
    description={t('look.playerArtNote')}
  >
    <SegmentedControl
      label={t('look.playerArt')}
      value={settings.playerArt}
      options={playerArts}
      onChange={(v) => settings.setPlayerArt(v)}
    />
  </SettingRow>

  <SettingRow
    label={t('look.cover')}
    description={t('look.coverNote')}
  >
    <SegmentedControl
      label={t('look.cover')}
      value={settings.artCoverBg ? 'on' : 'off'}
      options={[
        { value: 'off', label: t('common.off') },
        { value: 'on', label: t('common.on') }
      ]}
      onChange={(v) => settings.setArtCoverBg(v === 'on')}
    />
  </SettingRow>

  <SettingRow
    label={t('look.carousel')}
    description={t('look.carouselNote')}
  >
    <SegmentedControl
      label={t('look.carousel')}
      value={settings.artHideCarousel ? 'hide' : 'show'}
      options={[
        { value: 'show', label: t('common.show') },
        { value: 'hide', label: t('common.hide') }
      ]}
      onChange={(v) => settings.setArtHideCarousel(v === 'hide')}
    />
  </SettingRow>

  <SettingRow
    label={t('look.seek')}
    description={t('look.seekNote')}
  >
    <SegmentedControl
      label={t('look.seek')}
      value={settings.seekStyle}
      options={seekStyles}
      onChange={(v) => settings.setSeekStyle(v)}
    />
  </SettingRow>

  <SettingRow
    label={t('look.queue')}
    description={t('look.queueNote')}
  >
    <SegmentedControl
      label={t('look.queue')}
      value={settings.playerQueuePane ? 'on' : 'off'}
      options={[
        { value: 'off', label: t('common.off') },
        { value: 'on', label: t('common.on') }
      ]}
      onChange={(v) => settings.setPlayerQueuePane(v === 'on')}
    />
  </SettingRow>

  <SettingRow
    label={t('look.queuePlace')}
    description={t('look.queuePlaceNote')}
  >
    <SegmentedControl
      label={t('look.queuePlace')}
      value={settings.queuePanePlacement}
      options={queuePlacements}
      onChange={(v) => settings.setQueuePanePlacement(v)}
    />
  </SettingRow>

  <SettingRow
    label={t('look.disc')}
    description={t('look.discNote')}
  >
    <SegmentedControl
      label={t('look.disc')}
      value={settings.footerArtDisc ? 'on' : 'off'}
      options={[
        { value: 'off', label: t('common.off') },
        { value: 'on', label: t('common.on') }
      ]}
      onChange={(v) => settings.setFooterArtDisc(v === 'on')}
    />
  </SettingRow>

  <SettingRow
    label={t('look.closing')}
    description={t('look.closingNote')}
  >
    {#if settings.trayAvailable}
      <SegmentedControl
        label={t('look.closing')}
        value={settings.closeAction}
        options={closeActions}
        onChange={(v) => settings.setCloseAction(v)}
      />
    {:else}
      <!-- Reported, not offered. Without an icon in the notification area a
           hidden window is a process the user can hear and cannot reach, so the
           close button quits whatever the stored setting says — and the Rust
           side enforces that, not this screen. The same rule as the window
           effect above: say what was granted. -->
      <span class="readout">{t('look.noTray')}</span>
    {/if}
  </SettingRow>

  <SettingRow
    label={t('settings.sum.mini')}
    description={t('look.miniNote')}
  >
    <span class="readout">{miniModeLabel}</span>
  </SettingRow>
</SettingsPage>

<style>
  .skins {
    display: flex;
    gap: 10px;
    width: 100%;
  }

  /* Cards become unreadable much below this; stack them instead of shrinking. */
  @media (width < 720px) {
    .skins {
      flex-direction: column;
    }
  }

  /* The live mark and the switch that lights it, on one line. */
  .preview {
    display: flex;
    align-items: center;
    gap: 12px;
  }

  /* Reported state, not a control: no border, no hover, nothing to press. */
  .readout {
    font-size: 12.5px;
    color: var(--text-muted);
    text-align: right;
  }
</style>
