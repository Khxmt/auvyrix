<script lang="ts">
  /** The rows of the banner over Artists and Genres, on the Look and Feel page. */

  import { t } from '../../i18n/index.svelte';
  import SegmentedControl from '../../settings/SegmentedControl.svelte';
  import SettingRow from '../../settings/SettingRow.svelte';
  import { settings } from '../../stores/settings.svelte';

  const options: { value: 'off' | 'on'; label: string }[] = $derived([
    { value: 'off', label: t('common.off') },
    { value: 'on', label: t('common.on') }
  ]);
</script>

<SettingRow label={t('look.hero')} description={t('look.heroNote')}>
  <SegmentedControl
    label={t('look.hero')}
    value={settings.heroes.show ? 'on' : 'off'}
    {options}
    onChange={(v) => settings.saveHeroes({ show: v === 'on' })}
  />
</SettingRow>

{#if settings.heroes.show}
  <SettingRow label={t('look.hero.online')} description={t('look.hero.onlineNote')}>
    <SegmentedControl
      label={t('look.hero.online')}
      value={settings.heroes.online ? 'on' : 'off'}
      {options}
      onChange={(v) => settings.saveHeroes({ online: v === 'on' })}
    />
  </SettingRow>
{/if}
