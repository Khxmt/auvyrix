<script lang="ts">
  /** Settings. Appearance and Audio work today; the other sections render
   *  disabled with the roadmap phase that implements them, so the screen never
   *  implies more than the app can do. */

  import SettingsSection from '../settings/SettingsSection.svelte';
  import SettingRow from '../settings/SettingRow.svelte';
  import SegmentedControl from '../settings/SegmentedControl.svelte';
  import Select from '../settings/Select.svelte';
  import SkinCard from '../settings/SkinCard.svelte';
  import Icon from '../icons/Icon.svelte';
  import { BUFFER_MS_OPTIONS, settings } from '../stores/settings.svelte';
  import type { DensityId, MotionId, SkinId, ThemeId } from '../stores/settings.svelte';
  import { player } from '../stores/player.svelte';
  import { ipc, IpcUnavailableError, type AppInfo, type DeviceInfo } from '../ipc';
  import { library } from '../stores/library.svelte';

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

  const densities: { value: DensityId; label: string }[] = [
    { value: 'comfortable', label: 'Comfortable' },
    { value: 'compact', label: 'Compact' }
  ];

  const motions: { value: MotionId; label: string }[] = [
    { value: 'full', label: 'Full' },
    { value: 'reduced', label: 'Reduced' }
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

  let info = $state<AppInfo | null>(null);

  $effect(() => {
    ipc
      .appInfo()
      .then((i) => (info = i))
      .catch((e) => {
        if (!(e instanceof IpcUnavailableError)) console.error('app_info failed', e);
      });
  });

  // --- audio ---------------------------------------------------------------

  /** Value standing for "system default" in the picker. `<select>` carries
   *  strings, and the stored setting is null for the default. */
  const DEFAULT_DEVICE = '';

  let devices = $state<DeviceInfo[]>([]);

  $effect(() => {
    ipc
      .listOutputDevices()
      .then((d) => (devices = d))
      .catch((e) => {
        if (!(e instanceof IpcUnavailableError)) console.error('list_output_devices failed', e);
      });
  });

  /** The stored device, when enumeration did not return it — unplugged, or
   *  disabled in Sound settings. Kept as an option rather than dropped, so an
   *  absent DAC does not silently rewrite the choice to the default. */
  const missingDevice = $derived(
    settings.deviceId !== null && !devices.some((d) => d.id === settings.deviceId)
      ? settings.deviceId
      : null
  );

  const deviceOptions = $derived([
    { value: DEFAULT_DEVICE, label: 'System default' },
    ...devices.map((d) => ({
      value: d.id,
      label: d.is_default ? `${d.name} (default)` : d.name
    })),
    ...(missingDevice !== null
      ? [{ value: missingDevice, label: `${missingDevice} (not connected)` }]
      : [])
  ]);

  const bufferOptions = BUFFER_MS_OPTIONS.map((ms) => ({ value: String(ms), label: `${ms} ms` }));

  /** Rates the chosen endpoint advertises, for the row's detail line. These
   *  come from shared-mode enumeration; exclusive-mode support for a given
   *  rate and depth is only known once `IsFormatSupported` answers at open
   *  time, so this is a hint, not a promise. */
  const advertisedRates = $derived.by(() => {
    const id = settings.deviceId;
    const device = id === null ? devices.find((d) => d.is_default) : devices.find((d) => d.id === id);
    const rates = device?.sample_rates ?? [];
    if (rates.length === 0) return null;
    return rates.map((r) => (r % 1000 === 0 ? r / 1000 : (r / 1000).toFixed(1))).join(' / ');
  });

  // --- library -------------------------------------------------------------

  let newFolder = $state('');
  let libraryError = $state<string | null>(null);
  let busy = $state(false);

  /** The counts and the scan state live in the library store rather than here,
   *  so a scan started from this screen also refreshes the browse screens when
   *  it finishes. The store owns the polling and stops it with the scan. */
  $effect(() => library.watchScan());

  async function addFolder() {
    const path = newFolder.trim();
    if (!path || busy) return;
    busy = true;
    libraryError = null;
    try {
      await settings.addFolder(path);
      newFolder = '';
      // Adding a folder starts a scan on the Rust side; the browse lists and
      // the artwork memo are stale from this moment.
      library.invalidate();
    } catch (e) {
      libraryError =
        e instanceof IpcUnavailableError
          ? 'Music folders need the desktop app; they are unavailable in a browser.'
          : String(e);
    } finally {
      busy = false;
    }
  }

  async function removeFolder(path: string) {
    if (busy) return;
    busy = true;
    libraryError = null;
    try {
      await settings.removeFolder(path);
      library.invalidate();
    } catch (e) {
      if (!(e instanceof IpcUnavailableError)) libraryError = String(e);
    } finally {
      busy = false;
    }
  }

  async function rescan() {
    libraryError = null;
    try {
      await ipc.scanLibrary();
      await library.refreshStatus();
    } catch (e) {
      if (!(e instanceof IpcUnavailableError)) libraryError = String(e);
    }
  }

  /** Hours and minutes of audio, or null when the library is empty. */
  const libraryDuration = $derived.by(() => {
    const seconds = library.stats?.duration ?? 0;
    if (seconds <= 0) return null;
    const hours = Math.floor(seconds / 3600);
    const minutes = Math.round((seconds % 3600) / 60);
    return hours > 0 ? `${hours} h ${minutes} min` : `${minutes} min`;
  });

  /** One line describing the library, or what it is doing. */
  const libraryStatus = $derived.by(() => {
    if (library.scanning) {
      const total = library.scan?.files_total ?? 0;
      const seen = Math.min(library.scan?.files_seen ?? 0, total);
      return total > 0 ? `Scanning — ${seen} of ${total} files` : 'Scanning…';
    }
    if (!library.stats || library.stats.tracks === 0) return 'Nothing indexed yet';
    const parts = [
      `${library.stats.tracks} ${library.stats.tracks === 1 ? 'track' : 'tracks'}`,
      `${library.stats.albums} ${library.stats.albums === 1 ? 'album' : 'albums'}`,
      `${library.stats.artists} ${library.stats.artists === 1 ? 'artist' : 'artists'}`
    ];
    if (libraryDuration) parts.push(libraryDuration);
    return parts.join(' · ');
  });

  /** What the engine actually opened, not what was asked for. The device can
   *  refuse exclusive mode or the source's rate, and the only honest readout
   *  is the one the engine reports back. */
  const outputStatus = $derived.by(() => {
    const rate = player.deviceRate;
    if (rate === 0) return 'Nothing open';
    const khz = rate % 1000 === 0 ? rate / 1000 : (rate / 1000).toFixed(1);
    const bits = player.deviceBits > 0 ? `${player.deviceBits}-bit ` : '';
    const mode = player.exclusive ? 'exclusive' : 'shared';
    return `${khz} kHz · ${bits}${mode} · ${player.bitPerfect ? 'bit-perfect' : 'not bit-perfect'}`;
  });
</script>

<div class="settings">
  <header class="head">
    <h1>Settings</h1>
    <p>Audio output, library, and appearance.</p>
  </header>

  <SettingsSection
    title="Appearance"
    icon="settings"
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
  </SettingsSection>

  <SettingsSection
    title="Audio"
    icon="waveform"
    blurb="Output device and the bit-perfect path. Exclusive mode alone is not bit-perfect: it also needs the DSP chain fully bypassed and the device accepting the source's exact rate and depth."
  >
    <SettingRow
      label="Output device"
      description={advertisedRates
        ? `WASAPI endpoint used for playback. Advertises ${advertisedRates} kHz.`
        : 'WASAPI endpoint used for playback.'}
    >
      <Select
        label="Output device"
        value={settings.deviceId ?? DEFAULT_DEVICE}
        options={deviceOptions}
        onChange={(id) => settings.setDevice(id === DEFAULT_DEVICE ? null : id)}
      />
    </SettingRow>

    <SettingRow
      label="Exclusive mode"
      description="Take the device, bypassing the Windows mixer. Other applications lose audio while a track plays."
    >
      <SegmentedControl
        label="Exclusive mode"
        value={settings.exclusive ? 'on' : 'off'}
        options={[
          { value: 'off', label: 'Off' },
          { value: 'on', label: 'On' }
        ]}
        onChange={(v) => settings.setExclusive(v === 'on')}
      />
    </SettingRow>

    <SettingRow
      label="Buffer size"
      description="Exclusive-mode device period. Shorter is tighter; too short for the device underruns. Shared mode ignores it — there the mixer sets the period."
    >
      <SegmentedControl
        label="Buffer size"
        value={String(settings.bufferMs)}
        options={bufferOptions}
        onChange={(ms) => settings.setBufferMs(Number(ms))}
      />
    </SettingRow>

    <SettingRow label="Output status" description="What the engine opened, as it reports it.">
      <span class="readout" class:bitperfect={player.bitPerfect}>{outputStatus}</span>
    </SettingRow>
  </SettingsSection>

  <SettingsSection
    title="Library"
    icon="folder"
    blurb="Folders the scanner indexes and watches. Auvyrix reads audio and artwork from these paths and nowhere else."
  >
    <SettingRow
      label="Music folders"
      description="Scanned on demand, then watched: files added or re-tagged while Auvyrix runs are picked up on their own."
      stacked
    >
      <div class="folders">
        {#if settings.folders.length > 0}
          <ul>
            {#each settings.folders as folder (folder)}
              <li>
                <Icon name="folder" size={15} />
                <span class="path" title={folder}>{folder}</span>
                <button
                  type="button"
                  class="remove"
                  onclick={() => removeFolder(folder)}
                  disabled={busy}
                  aria-label="Remove {folder} and forget its tracks"
                >
                  <Icon name="close" size={14} />
                </button>
              </li>
            {/each}
          </ul>
        {/if}

        <form
          class="picker"
          onsubmit={(e) => {
            e.preventDefault();
            addFolder();
          }}
        >
          <Icon name="plus" size={16} />
          <input
            type="text"
            bind:value={newFolder}
            placeholder="C:\Users\you\Music"
            spellcheck="false"
            autocomplete="off"
            aria-label="Music folder to add"
          />
          <button type="submit" class="go" disabled={busy || newFolder.trim() === ''}>Add</button>
        </form>

        {#if libraryError}
          <p class="error" role="alert">{libraryError}</p>
        {/if}
      </div>
    </SettingRow>

    <SettingRow label="Indexed" description={libraryStatus}>
      {#if library.scanning}
        <button type="button" class="go" onclick={() => ipc.cancelScan()}>Stop</button>
      {:else}
        <button
          type="button"
          class="go"
          onclick={rescan}
          disabled={settings.folders.length === 0}
          title={settings.folders.length === 0 ? 'Add a music folder first' : 'Rescan now'}
        >
          Rescan
        </button>
      {/if}
    </SettingRow>
  </SettingsSection>

  <SettingsSection
    title="Playback"
    icon="equalizer"
    blurb="Equalizer, tone controls, ReplayGain, and crossfade."
    phase={5}
  >
    <SettingRow label="Equalizer" description="10-band graphic EQ, 31 Hz to 16 kHz.">
      <SegmentedControl
        label="Equalizer"
        value={'off'}
        options={[
          { value: 'off', label: 'Off' },
          { value: 'on', label: 'On' }
        ]}
        onChange={() => {}}
      />
    </SettingRow>
  </SettingsSection>

  <footer class="about">
    <span>Auvyrix {info?.version ?? ''}</span>
    <span>GPL-3.0-or-later · an independent clean-room implementation</span>
  </footer>
</div>

<style>
  .settings {
    display: flex;
    flex-direction: column;
    gap: 14px;
    max-width: 920px;
    margin-inline: auto;
    padding: 26px 28px 40px;
    animation: rise var(--t-slow) var(--ease-out);
  }

  @keyframes rise {
    from {
      opacity: 0;
      translate: 0 8px;
    }
    to {
      opacity: 1;
      translate: 0 0;
    }
  }

  .head {
    margin-bottom: 2px;
  }

  h1 {
    font-size: 24px;
  }

  .head p {
    margin: 4px 0 0;
    color: var(--text-muted);
  }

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

  .folders {
    display: flex;
    flex-direction: column;
    gap: 8px;
    width: 100%;
  }

  .folders ul {
    display: flex;
    flex-direction: column;
    gap: 4px;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .folders li {
    display: flex;
    align-items: center;
    gap: 9px;
    padding: 0 6px 0 10px;
    height: var(--ctl-size);
    border: 1px solid var(--border);
    border-radius: var(--r-sm);
    background: var(--bg-base);
    color: var(--text-faint);
  }

  .path {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: 12.5px;
    color: var(--text);
  }

  .remove {
    flex: none;
    display: grid;
    place-items: center;
    width: 26px;
    height: 26px;
    border-radius: var(--r-sm);
    color: var(--text-faint);
    transition:
      background var(--t-fast) var(--ease-out),
      color var(--t-fast) var(--ease-out);
  }

  .remove:hover:not(:disabled) {
    background: var(--bg-hover);
    color: var(--text);
  }

  .picker {
    display: flex;
    align-items: center;
    gap: 9px;
    padding: 0 6px 0 10px;
    height: var(--ctl-size);
    border: 1px solid var(--border);
    border-radius: var(--r-sm);
    background: var(--bg-base);
    color: var(--text-faint);
  }

  .picker input {
    flex: 1;
    min-width: 0;
    border: 0;
    background: none;
    outline: none;
    font: inherit;
    font-size: 12.5px;
    color: var(--text);
  }

  .picker input::placeholder {
    color: var(--text-faint);
  }

  .go {
    flex: none;
    padding: 0 12px;
    height: calc(var(--ctl-size) - 8px);
    border-radius: calc(var(--r-sm) - 2px);
    background: var(--bg-selected);
    font-size: 12.5px;
    font-weight: 500;
    color: var(--accent);
    transition: scale var(--t-fast) var(--ease-spring);
  }

  .go:active:not(:disabled) {
    scale: var(--press-scale);
  }

  .go:disabled,
  .remove:disabled {
    opacity: 0.45;
    cursor: default;
  }

  .error {
    margin: 0;
    font-size: 12px;
    color: var(--danger);
  }

  /* Reported state, not a control: no border, no hover, nothing to press. */
  .readout {
    font-size: 12.5px;
    font-variant-numeric: tabular-nums;
    color: var(--text-muted);
    white-space: nowrap;
  }

  .readout.bitperfect {
    color: var(--accent);
  }

  .about {
    display: flex;
    flex-direction: column;
    gap: 2px;
    padding-top: 6px;
    font-size: 11.5px;
    color: var(--text-faint);
    text-align: center;
  }
</style>
