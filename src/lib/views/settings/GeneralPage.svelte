<script lang="ts">
  /** General: the answers from the setup page, to change afterwards, the way to
   *  the credits, and the ways to support Auvyrix. */

  import { t } from '../../i18n/index.svelte';
  import LanguagePicker from '../../settings/LanguagePicker.svelte';
  import RegionPicker from '../../settings/RegionPicker.svelte';
  import SettingRow from '../../settings/SettingRow.svelte';
  import SettingsPage from '../../settings/SettingsPage.svelte';
  import { clock } from '../../stores/clock.svelte';
  import { MAX_NICKNAME, settings } from '../../stores/settings.svelte';
  import { ui } from '../../stores/ui.svelte';
  import SupportRow from '../../support/SupportRow.svelte';

  function showHints() {
    // They start on the page the first of them is about.
    ui.go('songs');
    settings.setHintsDone(false);
  }
</script>

<SettingsPage title={t('general.title')} blurb={t('general.blurb')}>
  <SettingRow label={t('general.language')} description={t('general.languageNote')} stacked>
    <LanguagePicker />
  </SettingRow>

  <SettingRow
    label={t('general.region')}
    description={t('general.regionNote', { time: clock.time, place: clock.place })}
    stacked
  >
    <RegionPicker />
  </SettingRow>

  <SettingRow label={t('general.nickname')} description={t('general.nicknameNote')}>
    <input
      type="text"
      maxlength={MAX_NICKNAME}
      spellcheck="false"
      autocomplete="off"
      aria-label={t('general.nickname')}
      placeholder={t('general.nicknameHint')}
      value={settings.nickname}
      onchange={(e) => settings.setNickname(e.currentTarget.value)}
    />
  </SettingRow>

  <SettingRow label={t('general.hints')} description={t('general.hintsNote')}>
    <button type="button" onclick={showHints}>{t('general.hintsShow')}</button>
  </SettingRow>

  <SettingRow label={t('credits.title')} description={t('general.creditsNote')}>
    <button type="button" onclick={() => ui.openSettingsPage('credits')}>
      {t('common.open', { title: t('credits.title') })}
    </button>
  </SettingRow>

  <SupportRow />
</SettingsPage>

<style>
  input,
  button {
    height: var(--ctl-size);
    padding-inline: 12px;
    border: 1px solid var(--border);
    border-radius: var(--r-sm);
    background: var(--bg-base);
    font-size: 12.5px;
  }

  input {
    width: 200px;
    min-width: 0;
    user-select: text;
  }

  button:hover {
    background: var(--bg-hover);
  }
</style>
