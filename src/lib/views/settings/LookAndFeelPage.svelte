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
  import PulseMark from '../../PulseMark.svelte';
  import { ACCENT_PRESETS, settings } from '../../stores/settings.svelte';
  import type {
    ArtBackdropId,
    CloseActionId,
    DensityId,
    GradientId,
    MiniModeId,
    MotionId,
    QueuePlacementId,
    SeekStyleId,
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

  const seekStyles: { value: SeekStyleId; label: string }[] = [
    { value: 'default', label: 'Default' },
    { value: 'line', label: 'Line' },
    { value: 'pulse', label: 'Pulse' }
  ];

  const queuePlacements: { value: QueuePlacementId; label: string }[] = [
    { value: 'under', label: 'Under the artwork' },
    { value: 'side', label: 'Beside the rail' }
  ];

  const closeActions: { value: CloseActionId; label: string }[] = [
    { value: 'tray', label: 'Keep playing' },
    { value: 'quit', label: 'Quit' }
  ];

  /** The sizes, named as the title bar's menu names them. Reported here rather
   *  than offered: the size is chosen by opening one, which is also how you see
   *  what it looks like. */
  const MINI_LABELS: Record<MiniModeId, string> = {
    'square-sm': 'Small square · 220 × 220',
    'square-md': 'Medium square · 320 × 320',
    footer: 'Footer strip · 420 × 96',
    'footer-sm': 'Small footer · 280 × 72'
  };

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
    label="Icon colours"
    description="Give every icon in the nav rail and on this screen a colour of its own instead of the one the text around it has. The colour is picked from the icon's name, so each one keeps the same colour between runs — the rail does not reshuffle itself every time you open it. Off leaves the whole interface monochrome but for the accent."
  >
    <SegmentedControl
      label="Icon colours"
      value={settings.iconColors ? 'on' : 'off'}
      options={[
        { value: 'off', label: 'Off' },
        { value: 'on', label: 'On' }
      ]}
      onChange={(v) => settings.setIconColors(v === 'on')}
    />
  </SettingRow>

  <SettingRow
    label="Logo breathing"
    description="Light the pulse mark — in the title bar, on the player, on the mini player and at the foot of this screen — like an RGB LED: it fades up and down through six colours instead of sitting in the accent. Off leaves it still, in the accent you picked. Reduced motion stops it whichever way this is set."
  >
    <!-- The mark itself beside the switch, lit from the same `pulseBreathing`
         the title bar reads: this is the one control on the screen whose effect
         you otherwise have to look away from the screen to see, and under
         reduced motion the preview shows the still accent the switch cannot
         override. -->
    <div class="preview">
      <PulseMark size={22} breathing={settings.pulseBreathing} />
      <SegmentedControl
        label="Logo breathing"
        value={settings.pulseBreathOff ? 'off' : 'on'}
        options={[
          { value: 'off', label: 'Off' },
          { value: 'on', label: 'On' }
        ]}
        onChange={(v) => settings.setPulseBreathing(v === 'on')}
      />
    </div>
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

  <SettingRow
    label="Cover background"
    description="Put the playing cover behind the whole window: edge-to-edge and unblurred behind the artwork, fading across the title into a wash of its own colours under the controls, and running on under the title bar and the nav rail. The now-playing bar takes the same colours. Needs Album art set to Blend — that choice is whether the cover reaches the background at all, this one is how far it goes."
  >
    <SegmentedControl
      label="Cover background"
      value={settings.artCoverBg ? 'on' : 'off'}
      options={[
        { value: 'off', label: 'Off' },
        { value: 'on', label: 'On' }
      ]}
      onChange={(v) => settings.setArtCoverBg(v === 'on')}
    />
  </SettingRow>

  <SettingRow
    label="Artwork carousel"
    description="The row of covers in the player. Hiding it leaves the cover in the background as the artwork on the screen — the art still changes track when you drag across it. Needs Cover background on; without it there would be no artwork left."
  >
    <SegmentedControl
      label="Artwork carousel"
      value={settings.artHideCarousel ? 'hide' : 'show'}
      options={[
        { value: 'show', label: 'Show' },
        { value: 'hide', label: 'Hide' }
      ]}
      onChange={(v) => settings.setArtHideCarousel(v === 'hide')}
    />
  </SettingRow>

  <SettingRow
    label="Seek bar"
    description="Default is a rail with a round handle. Line swaps the handle for a thin marker across the rail. Pulse draws the part already played as an ECG trace that scrolls while the track runs. All three hide the handle until you point at them or take hold."
  >
    <SegmentedControl
      label="Seek bar"
      value={settings.seekStyle}
      options={seekStyles}
      onChange={(v) => settings.setSeekStyle(v)}
    />
  </SettingRow>

  <SettingRow
    label="Queue pane"
    description="Give the player a collapsible list of what is queued: title, artist, album, year and length, as text in columns, under the artwork. Off takes the key out of the player's header too — this is whether the deck has a list in it at all, not whether the list is open. Q opens and closes it while the player is up."
  >
    <SegmentedControl
      label="Queue pane"
      value={settings.playerQueuePane ? 'on' : 'off'}
      options={[
        { value: 'off', label: 'Off' },
        { value: 'on', label: 'On' }
      ]}
      onChange={(v) => settings.setPlayerQueuePane(v === 'on')}
    />
  </SettingRow>

  <SettingRow
    label="Queue pane position"
    description="Where that pane sits. Under the artwork is a wide band across the deck, with every column. Beside the rail stands it on end down the left edge of the player, flush against the nav rail, and the artwork and controls move over to make room — the pane then drops the columns it has no width for, year first. Needs the Queue pane on. A window too narrow to hold both lays the pane back under the artwork until there is room."
  >
    <SegmentedControl
      label="Queue pane position"
      value={settings.queuePanePlacement}
      options={queuePlacements}
      onChange={(v) => settings.setQueuePanePlacement(v)}
    />
  </SettingRow>

  <SettingRow
    label="Spinning disc"
    description="Draw the now-playing bar's cover as a disc that turns slowly while the track plays, and stops where it was when you pause. The player's own artwork is unaffected."
  >
    <SegmentedControl
      label="Spinning disc"
      value={settings.footerArtDisc ? 'on' : 'off'}
      options={[
        { value: 'off', label: 'Off' },
        { value: 'on', label: 'On' }
      ]}
      onChange={(v) => settings.setFooterArtDisc(v === 'on')}
    />
  </SettingRow>

  <SettingRow
    label="Closing the window"
    description="What the X does. Keep playing hides every window and leaves Auvyrix in the notification area with the music still running; the tray icon is the way back, and its menu has Quit. Ctrl+Q quits either way. This covers Alt+F4 and a close from the taskbar too, not only the button."
  >
    {#if settings.trayAvailable}
      <SegmentedControl
        label="Closing the window"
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
      <span class="readout">No tray icon — closing quits</span>
    {/if}
  </SettingRow>

  <SettingRow
    label="Mini player"
    description="The size the title bar's mini-player button opens, and the one its menu shows ticked. Chosen from that menu or from the tray; it is remembered, along with where you leave the window on screen."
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
