<script lang="ts">
  /** Look and Feel: every appearance axis in one place.
   *
   *  The axes are deliberately independent — theme owns colour, skin owns form
   *  and motion, density owns scale — so every combination works and none of
   *  them needs a second stylesheet per theme. `docs/ui-skins.md` has the
   *  contract; this screen is just its controls. */

  import SettingsPage from '../../settings/SettingsPage.svelte';
  import SettingRow from '../../settings/SettingRow.svelte';
  import SegmentedControl from '../../settings/SegmentedControl.svelte';
  import SkinCard from '../../settings/SkinCard.svelte';
  import ColorField from '../../settings/ColorField.svelte';
  import { ACCENT_PRESETS, settings } from '../../stores/settings.svelte';
  import type {
    ArtBackdropId,
    DensityId,
    GradientId,
    MotionId,
    SkinId,
    ThemeId,
    TransparencyId
  } from '../../stores/settings.svelte';

  const skins: { id: SkinId; name: string; blurb: string }[] = [
    {
      id: 'aurora',
      name: 'Aurora',
      blurb: 'Soft edges, flat surfaces, quiet motion. The default.'
    },
    {
      id: 'deck',
      name: 'Deck',
      blurb: 'Large artwork and chunky transport, with spring feedback on press.'
    },
    {
      id: 'mono',
      name: 'Mono',
      blurb: 'Square and dense, near-instant. Built for large libraries.'
    }
  ];

  const themes: { value: ThemeId; label: string }[] = [
    { value: 'dark', label: 'Dark' },
    { value: 'light', label: 'Light' },
    { value: 'system', label: 'System' }
  ];

  const gradients: { value: GradientId; label: string }[] = [
    { value: 'off', label: 'Off' },
    { value: 'soft', label: 'Soft' },
    { value: 'vivid', label: 'Vivid' }
  ];

  const densities: { value: DensityId; label: string }[] = [
    { value: 'comfortable', label: 'Comfortable' },
    { value: 'compact', label: 'Compact' }
  ];

  const motions: { value: MotionId; label: string }[] = [
    { value: 'full', label: 'Full' },
    { value: 'reduced', label: 'Reduced' }
  ];

  const transparencies: { value: TransparencyId; label: string }[] = [
    { value: 'off', label: 'Off' },
    { value: 'subtle', label: 'Subtle' },
    { value: 'strong', label: 'Strong' }
  ];

  const backdrops: { value: ArtBackdropId; label: string }[] = [
    { value: 'default', label: 'Default' },
    { value: 'blend', label: 'Blend' }
  ];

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
    if (settings.transparency === 'off') return 'Opaque window';
    const applied = settings.effect?.applied ?? null;
    // Null before the first answer has landed, which is a different thing from
    // a refusal and must not be reported as one.
    if (settings.effect === null) return 'Asking Windows…';
    if (applied === null) return 'Not available on this version of Windows';
    const names: Record<string, string> = {
      mica: 'Mica — the desktop wallpaper, tinted',
      acrylic: 'Acrylic — what is behind the window, blurred',
      blur: 'Blur — the legacy effect, all this build supports'
    };
    return names[applied] ?? applied;
  });
</script>

<SettingsPage
  title="Look and Feel"
  blurb="Theme sets the colours. Skin sets the shape and the motion. They are independent, so every combination works."
>
  <SettingRow
    label="Skin"
    description="Control shape, size, elevation, and animation. Each card previews itself."
    stacked
  >
    <div class="skins" role="radiogroup" aria-label="Interface skin" bind:this={skinGroup}>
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

  <SettingRow label="Theme" description="System follows the Windows light and dark setting.">
    <SegmentedControl
      label="Theme"
      value={settings.theme}
      options={themes}
      onChange={(v) => settings.setTheme(v)}
    />
  </SettingRow>

  <SettingRow
    label="Accent"
    description="Highlights, the focus ring, selection and the play button. A colour you pick is kept across both themes; the theme default follows the theme."
  >
    <ColorField
      label="Accent colour"
      value={settings.accent}
      presets={ACCENT_PRESETS}
      onChange={(accent) => settings.setAccent(accent)}
    />
  </SettingRow>

  <SettingRow
    label="UI gradients"
    description="How far the accent ramps across fills and surfaces. Off makes every accent fill flat."
  >
    <SegmentedControl
      label="UI gradients"
      value={settings.gradient}
      options={gradients}
      onChange={(v) => settings.setGradient(v)}
    />
  </SettingRow>

  <SettingRow label="Density" description="Tightens rows and controls without changing the skin.">
    <SegmentedControl
      label="Density"
      value={settings.density}
      options={densities}
      onChange={(v) => settings.setDensity(v)}
    />
  </SettingRow>

  <SettingRow
    label="Motion"
    description="Reduced removes transitions. Your system setting already forces this on; choosing Reduced here forces it on regardless."
  >
    <SegmentedControl
      label="Motion"
      value={settings.motion}
      options={motions}
      onChange={(v) => settings.setMotion(v)}
    />
  </SettingRow>

  <SettingRow
    label="App transparency"
    description="Let the desktop show through the title bar and the nav rail. The content area stays opaque so track lists stay readable."
  >
    <SegmentedControl
      label="App transparency"
      value={settings.transparency}
      options={transparencies}
      onChange={(v) => settings.setTransparency(v)}
    />
  </SettingRow>

  <SettingRow label="Window effect" description="What Windows granted, as it reports it.">
    <span class="readout">{effectStatus}</span>
  </SettingRow>

  <SettingRow
    label="Album art"
    description="How the full-screen player is backed. Default keeps the cover on the app surface; Blend bleeds a blurred copy into the background, picking up the gradient above. Blend is how the player ships."
  >
    <SegmentedControl
      label="Album art background"
      value={settings.artBackdrop}
      options={backdrops}
      onChange={(v) => settings.setArtBackdrop(v)}
    />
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

  /* Reported state, not a control: no border, no hover, nothing to press. */
  .readout {
    font-size: 12.5px;
    color: var(--text-muted);
    text-align: right;
  }
</style>
