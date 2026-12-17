<script lang="ts">
  /** Lyrics: where the viewer looks, and how it follows the music.
   *
   *  Two sources, both read by the Rust scanner (`library::lyrics`): the
   *  tags embedded in the audio file itself, and a `.lrc` file beside it.
   *  Embedding is container-specific underneath — USLT in MP3, `©lyr` in
   *  M4A, `LYRICS`/`UNSYNCEDLYRICS` in FLAC and Ogg — and the scanner hides
   *  that, so these controls speak of sources rather than of formats. */

  import SettingsPage from '../../settings/SettingsPage.svelte';
  import SettingRow from '../../settings/SettingRow.svelte';
  import SegmentedControl from '../../settings/SegmentedControl.svelte';
  import { settings } from '../../stores/settings.svelte';
  import type { LyricsFontSizeId } from '../../stores/settings.svelte';

  const fontSizes: { value: LyricsFontSizeId; label: string }[] = [
    { value: 'small', label: 'Small' },
    { value: 'medium', label: 'Medium' },
    { value: 'large', label: 'Large' }
  ];

  const onOff = [
    { value: 'off', label: 'Off' },
    { value: 'on', label: 'On' }
  ];
</script>

<SettingsPage
  title="Lyrics"
  blurb="The viewer beside the artwork in the full-screen player. It reads lyrics embedded in the audio file or a .lrc beside it, in any format the library can open."
>
  <SettingRow
    label="Show by default"
    description="Open the lyrics viewer when the player opens. Off leaves the artwork as it is, with the lyrics button in the player's header to bring the words in."
  >
    <SegmentedControl
      label="Show lyrics by default"
      value={settings.lyricsShowByDefault ? 'on' : 'off'}
      options={onOff}
      onChange={(v) => settings.setLyricsShowByDefault(v === 'on')}
    />
  </SettingRow>

  <SettingRow
    label="Follow the playing line"
    description="Highlight the synced line at the playback position and keep it in view, scrolling as the song moves. Plain (untimestamped) lyrics have no position to follow. Off leaves a viewer to read and scroll by hand."
  >
    <SegmentedControl
      label="Follow the playing line"
      value={settings.lyricsHighlight ? 'on' : 'off'}
      options={onOff}
      onChange={(v) => settings.setLyricsHighlight(v === 'on')}
    />
  </SettingRow>

  <SettingRow
    label="Text size"
    description="How large the viewer's words are set. Small fits more lines on screen; Large is for across the room."
  >
    <SegmentedControl
      label="Lyrics text size"
      value={settings.lyricsFontSize}
      options={fontSizes}
      onChange={(v) => settings.setLyricsFontSize(v)}
    />
  </SettingRow>

  <SettingRow
    label="Embedded lyrics"
    description="Read lyrics stored in the audio file's own tags: USLT in MP3, ©lyr in M4A/MP4, LYRICS and UNSYNCEDLYRICS in FLAC and Ogg. Text written in LRC form inside a tag is shown synced."
  >
    <SegmentedControl
      label="Embedded lyrics"
      value={settings.lyricsScanEmbedded ? 'on' : 'off'}
      options={onOff}
      onChange={(v) => settings.setLyricsScanEmbedded(v === 'on')}
    />
  </SettingRow>

  <SettingRow
    label="Sidecar .lrc files"
    description="Read a .lrc file with the same name beside the audio file — 01 Song.flac looks for 01 Song.lrc in the same folder. This is the usual home of timestamped lyrics."
  >
    <SegmentedControl
      label="Sidecar .lrc files"
      value={settings.lyricsScanSidecar ? 'on' : 'off'}
      options={onOff}
      onChange={(v) => settings.setLyricsScanSidecar(v === 'on')}
    />
  </SettingRow>

  <SettingRow
    label="Auto-search online"
    description="When a track has no lyrics locally, look the track up on LRCLIB (lrclib.net) and show what it has, synced where it can. This sends the track's title, artist, album and duration to LRCLIB. Off keeps the viewer local-only."
  >
    <SegmentedControl
      label="Auto-search lyrics online"
      value={settings.lyricsAutoSearch ? 'on' : 'off'}
      options={onOff}
      onChange={(v) => settings.setLyricsAutoSearch(v === 'on')}
    />
  </SettingRow>

  <SettingRow
    label="Write fetched lyrics into files"
    description="Save lyrics found online into the audio file's own tags — into the file itself — so the next scan finds them locally (falling back to a .lrc beside the file when the format takes no lyrics tag). While that file is playing the write waits until playback moves off it, so the audio being streamed is never rewritten under the decoder; the lyrics still show and sync right away."
  >
    <SegmentedControl
      label="Write fetched lyrics into files"
      value={settings.lyricsEmbedFetched ? 'on' : 'off'}
      options={onOff}
      onChange={(v) => settings.setLyricsEmbedFetched(v === 'on')}
    />
  </SettingRow>

  <SettingRow
    label="Preferred source"
    description="Which wins when a file carries embedded lyrics and a sidecar sits beside it. Embedded is what the file declares; Sidecar prefers the .lrc you placed there yourself, usually the synced one."
  >
    <SegmentedControl
      label="Preferred lyrics source"
      value={settings.lyricsPreferEmbedded ? 'embedded' : 'sidecar'}
      options={[
        { value: 'embedded', label: 'Embedded' },
        { value: 'sidecar', label: 'Sidecar .lrc' }
      ]}
      onChange={(v) => settings.setLyricsPreferEmbedded(v === 'embedded')}
    />
  </SettingRow>
</SettingsPage>
