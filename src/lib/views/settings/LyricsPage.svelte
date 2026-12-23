<script lang="ts">
  /** Lyrics: where the viewer looks, and how it follows the music.
   *
   *  Two sources, both read by the Rust scanner (`library::lyrics`): the
   *  tags embedded in the audio file itself, and a `.lrc` file beside it.
   *  Embedding is container-specific underneath — USLT in MP3, `©lyr` in
   *  M4A, `LYRICS`/`UNSYNCEDLYRICS` in FLAC and Ogg — and the scanner hides
   *  that, so these controls speak of sources rather than of formats. */

  import { t } from '../../i18n/index.svelte';
  import SettingsPage from '../../settings/SettingsPage.svelte';
  import SettingRow from '../../settings/SettingRow.svelte';
  import SegmentedControl from '../../settings/SegmentedControl.svelte';
  import { settings } from '../../stores/settings.svelte';
  import type { LyricsFontSizeId } from '../../stores/settings.svelte';

  const fontSizes: { value: LyricsFontSizeId; label: string }[] = $derived([
    { value: 'small', label: t('look.small') },
    { value: 'medium', label: t('look.medium') },
    { value: 'large', label: t('look.large') }
  ]);

  const onOff = $derived([
    { value: 'off', label: t('common.off') },
    { value: 'on', label: t('common.on') }
  ]);
</script>

<SettingsPage
  title={t('nav.lyrics')}
  blurb={t('lyr.blurb')}
>
  <SettingRow
    label={t('lyr.show')}
    description={t('lyr.showNote')}
  >
    <SegmentedControl
      label={t('lyr.showGroup')}
      value={settings.lyricsShowByDefault ? 'on' : 'off'}
      options={onOff}
      onChange={(v) => settings.setLyricsShowByDefault(v === 'on')}
    />
  </SettingRow>

  <SettingRow
    label={t('lyr.follow')}
    description={t('lyr.followNote')}
  >
    <SegmentedControl
      label={t('lyr.follow')}
      value={settings.lyricsHighlight ? 'on' : 'off'}
      options={onOff}
      onChange={(v) => settings.setLyricsHighlight(v === 'on')}
    />
  </SettingRow>

  <SettingRow
    label={t('lyr.size')}
    description={t('lyr.sizeNote')}
  >
    <SegmentedControl
      label={t('lyr.sizeGroup')}
      value={settings.lyricsFontSize}
      options={fontSizes}
      onChange={(v) => settings.setLyricsFontSize(v)}
    />
  </SettingRow>

  <SettingRow
    label={t('lyrics.embedded')}
    description={t('lyr.embeddedNote')}
  >
    <SegmentedControl
      label={t('lyrics.embedded')}
      value={settings.lyricsScanEmbedded ? 'on' : 'off'}
      options={onOff}
      onChange={(v) => settings.setLyricsScanEmbedded(v === 'on')}
    />
  </SettingRow>

  <SettingRow
    label={t('lyr.sidecar')}
    description={t('lyr.sidecarNote')}
  >
    <SegmentedControl
      label={t('lyr.sidecar')}
      value={settings.lyricsScanSidecar ? 'on' : 'off'}
      options={onOff}
      onChange={(v) => settings.setLyricsScanSidecar(v === 'on')}
    />
  </SettingRow>

  <SettingRow
    label={t('lyr.auto')}
    description={t('lyr.autoNote')}
  >
    <SegmentedControl
      label={t('lyr.autoGroup')}
      value={settings.lyricsAutoSearch ? 'on' : 'off'}
      options={onOff}
      onChange={(v) => settings.setLyricsAutoSearch(v === 'on')}
    />
  </SettingRow>

  <SettingRow
    label={t('lyr.write')}
    description={t('lyr.writeNote')}
  >
    <SegmentedControl
      label={t('lyr.write')}
      value={settings.lyricsEmbedFetched ? 'on' : 'off'}
      options={onOff}
      onChange={(v) => settings.setLyricsEmbedFetched(v === 'on')}
    />
  </SettingRow>

  <SettingRow
    label={t('lyr.source')}
    description={t('lyr.sourceNote')}
  >
    <SegmentedControl
      label={t('lyr.sourceGroup')}
      value={settings.lyricsPreferEmbedded ? 'embedded' : 'sidecar'}
      options={[
        { value: 'embedded', label: t('lyr.embeddedOption') },
        { value: 'sidecar', label: t('lyr.sidecarOption') }
      ]}
      onChange={(v) => settings.setLyricsPreferEmbedded(v === 'embedded')}
    />
  </SettingRow>
</SettingsPage>
