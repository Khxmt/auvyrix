<script lang="ts">
  /** Streaming: which of its pages the sidebar shows.
   *
   *  Streaming itself is phase 7 and is not built yet — Radio, Podcasts and
   *  Servers are placeholder screens that say so. These switches therefore
   *  govern visibility only: they are all Hide by default so the sidebar
   *  offers only screens that work, and showing a page puts its placeholder
   *  in the rail, nothing more. When phase 7 lands, the placeholders are
   *  replaced in place and these switches keep meaning exactly this. */

  import SettingsPage from '../../settings/SettingsPage.svelte';
  import SettingRow from '../../settings/SettingRow.svelte';
  import SegmentedControl from '../../settings/SegmentedControl.svelte';
  import { settings } from '../../stores/settings.svelte';

  const showHide = [
    { value: 'show', label: 'Show' },
    { value: 'hide', label: 'Hide' }
  ];
</script>

<SettingsPage
  title="Streaming"
  blurb="Streaming is not built yet (phase 7). These switches only choose which of its placeholder pages appear in the sidebar — all three are hidden by default. Showing one changes nothing else: nothing streams until phase 7 lands."
>
  <SettingRow
    label="Radio"
    description="Internet radio stations, no account needed. Not built yet: showing it puts the Radio placeholder page in the sidebar."
  >
    <SegmentedControl
      label="Show Radio in the sidebar"
      value={settings.streamingShowRadio ? 'show' : 'hide'}
      options={showHide}
      onChange={(v) => settings.setStreamingShowRadio(v === 'show')}
    />
  </SettingRow>

  <SettingRow
    label="Podcasts"
    description="Podcast subscriptions by feed URL, with offline listening. Not built yet: showing it puts the Podcasts placeholder page in the sidebar."
  >
    <SegmentedControl
      label="Show Podcasts in the sidebar"
      value={settings.streamingShowPodcasts ? 'show' : 'hide'}
      options={showHide}
      onChange={(v) => settings.setStreamingShowPodcasts(v === 'show')}
    />
  </SettingRow>

  <SettingRow
    label="Servers"
    description="Your own Subsonic or DLNA server. Not built yet: showing it puts the Servers placeholder page in the sidebar."
  >
    <SegmentedControl
      label="Show Servers in the sidebar"
      value={settings.streamingShowServers ? 'show' : 'hide'}
      options={showHide}
      onChange={(v) => settings.setStreamingShowServers(v === 'show')}
    />
  </SettingRow>
</SettingsPage>
