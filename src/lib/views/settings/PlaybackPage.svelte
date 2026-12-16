<script lang="ts">
  /** Playback processing. Nothing here works yet: the DSP chain is phase 5.
   *
   *  Shown rather than hidden, and inert rather than fake. Hiding it would
   *  leave no sign the setting is coming; rendering it live would be a lie
   *  about what the engine does. */

  import SettingsPage from '../../settings/SettingsPage.svelte';
  import SettingRow from '../../settings/SettingRow.svelte';
  import SegmentedControl from '../../settings/SegmentedControl.svelte';

  const onOff = [
    { value: 'off', label: 'Off' },
    { value: 'on', label: 'On' }
  ];
</script>

<SettingsPage
  title="Playback"
  blurb="Equalizer, tone controls, ReplayGain, and crossfade. Each one takes the signal off the bit-perfect path while it is engaged."
  phase={5}
>
  <SettingRow label="Equalizer" description="10-band graphic EQ, 31 Hz to 16 kHz.">
    <SegmentedControl label="Equalizer" value={'off'} options={onOff} onChange={() => {}} />
  </SettingRow>

  <SettingRow label="ReplayGain" description="Apply the gain tagged in the file, track or album.">
    <SegmentedControl label="ReplayGain" value={'off'} options={onOff} onChange={() => {}} />
  </SettingRow>

  <SettingRow label="Crossfade" description="Overlap the end of one track with the start of the next.">
    <SegmentedControl label="Crossfade" value={'off'} options={onOff} onChange={() => {}} />
  </SettingRow>
</SettingsPage>
