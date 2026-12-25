<script lang="ts">
  /** Audio output: which endpoint, exclusive or shared, and the device period.
   *
   *  The output status is reported by the engine, never derived here. Exclusive
   *  mode alone is not bit-perfect — see the blurb and `docs/architecture.md`. */

  import { t } from '../../i18n/index.svelte';
  import SettingsPage from '../../settings/SettingsPage.svelte';
  import SettingRow from '../../settings/SettingRow.svelte';
  import SegmentedControl from '../../settings/SegmentedControl.svelte';
  import Select from '../../settings/Select.svelte';
  import { BUFFER_MS_OPTIONS, settings } from '../../stores/settings.svelte';
  import { player } from '../../stores/player.svelte';
  import { ipc, IpcUnavailableError, type DeviceInfo } from '../../ipc';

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
    { value: DEFAULT_DEVICE, label: t('audio.systemDefault') },
    ...devices.map((d) => ({
      value: d.id,
      label: d.is_default ? t('audio.isDefault', { name: d.name }) : d.name
    })),
    ...(missingDevice !== null
      ? [{ value: missingDevice, label: t('audio.missing', { name: missingDevice }) }]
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

  /** What the engine actually opened, not what was asked for. The device can
   *  refuse exclusive mode or the source's rate, and the only honest readout
   *  is the one the engine reports back. */
  const outputStatus = $derived.by(() => {
    const rate = player.deviceRate;
    if (rate === 0) return t('settings.sum.nothingOpen');
    const khz = rate % 1000 === 0 ? rate / 1000 : (rate / 1000).toFixed(1);
    const bits = player.deviceBits > 0 ? `${player.deviceBits}-bit ` : '';
    const mode = player.exclusive ? 'exclusive' : 'shared';
    return `${khz} kHz · ${bits}${mode} · ${player.bitPerfect ? 'bit-perfect' : t('audio.notBitPerfect')}`;
  });
</script>

<SettingsPage
  title={t('audio.title')}
  blurb={t('audio.blurb')}
>
  <SettingRow
    label={t('audio.device')}
    description={advertisedRates
      ? t('audio.deviceRates', { rates: advertisedRates })
      : t('audio.deviceNote')}
  >
    <Select
      label={t('audio.device')}
      value={settings.deviceId ?? DEFAULT_DEVICE}
      options={deviceOptions}
      onChange={(id) => settings.setDevice(id === DEFAULT_DEVICE ? null : id)}
    />
  </SettingRow>

  <SettingRow
    label={t('audio.bitPerfect')}
    description={t('audio.bitPerfectNote')}
  >
    <SegmentedControl
      label={t('audio.bitPerfect')}
      value={settings.bitPerfect ? 'on' : 'off'}
      options={[
        { value: 'off', label: t('common.off') },
        { value: 'on', label: t('common.on') }
      ]}
      onChange={(v) => settings.setBitPerfect(v === 'on')}
    />
  </SettingRow>

  <SettingRow
    label={t('audio.exclusive')}
    description={settings.bitPerfect ? t('audio.exclusiveForced') : t('audio.exclusiveNote')}
  >
    <SegmentedControl
      label={t('audio.exclusive')}
      disabled={settings.bitPerfect}
      value={settings.exclusive || settings.bitPerfect ? 'on' : 'off'}
      options={[
        { value: 'off', label: t('common.off') },
        { value: 'on', label: t('common.on') }
      ]}
      onChange={(v) => settings.setExclusive(v === 'on')}
    />
  </SettingRow>

  <SettingRow
    label={t('audio.buffer')}
    description={t('audio.bufferNote')}
  >
    <SegmentedControl
      label={t('audio.buffer')}
      value={String(settings.bufferMs)}
      options={bufferOptions}
      onChange={(ms) => settings.setBufferMs(Number(ms))}
    />
  </SettingRow>

  <SettingRow
    label={t('audio.status')}
    description={player.blockersLabel
      ? t('badge.why', { reasons: player.blockersLabel })
      : t('audio.statusNote')}
  >
    <span class="readout" class:bitperfect={player.bitPerfect}>{outputStatus}</span>
  </SettingRow>
</SettingsPage>

<style>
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
</style>
