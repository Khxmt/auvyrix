<script lang="ts">
  /** Credits: whose work Auvyrix is made with, and on what terms.
   *
   *  Most of these licences ask for their notice to go wherever the program
   *  does, so this page is how Auvyrix keeps to them and not a courtesy. The
   *  list is generated (`tools/gen_credits.mjs`); do not add to it by hand. */

  import { formatNumber, t } from '../../i18n/index.svelte';
  import CreditRow from '../../credits/CreditRow.svelte';
  import LicenseText from '../../credits/LicenseText.svelte';
  import {
    FEATURED,
    loadCredits,
    loadOwnLicense,
    SERVICES,
    type Credits,
    type Library
  } from '../../credits';
  import SettingRow from '../../settings/SettingRow.svelte';
  import SettingsPage from '../../settings/SettingsPage.svelte';
  import SettingsSection from '../../settings/SettingsSection.svelte';
  import { ipc, IpcUnavailableError, type Credit } from '../../ipc';
  import { toast } from '../../stores/toast.svelte';
  import presets from '../../visualizer/presets.json';

  let credits = $state.raw<Credits | null>(null);
  let failed = $state(false);
  let query = $state('');

  $effect(() => {
    loadCredits()
      .then((loaded) => (credits = loaded))
      .catch((e) => {
        failed = true;
        console.error('the credits could not be loaded', e);
      });
  });

  const featured = $derived(
    FEATURED.flatMap(({ name, use }) => {
      const library = credits?.libraries.find((l) => l.name === name);
      return library ? [{ library, use }] : [];
    })
  );

  /** By name or by licence, so "mpl" finds what is under the MPL. */
  const shown = $derived.by(() => {
    const words = query.trim().toLowerCase();
    return (credits?.libraries ?? []).filter((l) =>
      `${l.title} ${l.license}`.toLowerCase().includes(words)
    );
  });

  const byTitle = [...presets].sort((a, b) => a.title.localeCompare(b.title, 'en'));

  function open(credit: Credit) {
    ipc.creditsOpenPage(credit).catch((e) => {
      if (!(e instanceof IpcUnavailableError)) toast.error(t('common.browserFailed'));
    });
  }
</script>

{#snippet page(title: string, credit: Credit)}
  <button
    type="button"
    class="open"
    aria-label={t('credits.openPageOf', { title })}
    onclick={() => open(credit)}
  >
    {t('credits.openPage')}
  </button>
{/snippet}

{#snippet entry(library: Library, description?: string)}
  <CreditRow
    title={library.title}
    version={library.version}
    license={library.license}
    {description}
  >
    {@render page(library.title, library)}
    {#each library.texts as index (index)}
      <LicenseText title={library.title} text={credits?.texts[index] ?? ''} />
    {/each}
  </CreditRow>
{/snippet}

<SettingsPage
  title={t('credits.title')}
  blurb={t('credits.blurb')}
  parent={{ page: 'general', title: t('general.title') }}
  bare
>
  <SettingsSection title={t('credits.statements')} icon="info">
    <CreditRow title="Auvyrix" license="GPL-3.0-or-later" description={t('credits.own')}>
      {@render page('Auvyrix', { from: 'project', name: 'auvyrix' })}
      {#await loadOwnLicense() then text}
        <LicenseText title="GPL-3.0" {text} />
      {/await}
    </CreditRow>
    <p>{t('credits.independent')}</p>
    <p>{t('credits.trademarks')}</p>
  </SettingsSection>

  {#if failed}
    <p class="note" role="alert">{t('common.wentWrong')}</p>
  {/if}

  <SettingsSection title={t('credits.main')} icon="heart" blurb={t('credits.mainNote')}>
    {#each featured as { library, use } (library.name)}
      {@render entry(library, t(use))}
    {/each}
  </SettingsSection>

  <SettingsSection title={t('credits.services')} icon="globe" blurb={t('credits.servicesNote')}>
    {#each SERVICES as service (service.id)}
      <SettingRow label={service.title} description={t(service.use)}>
        {@render page(service.title, { from: 'project', name: service.id })}
      </SettingRow>
    {/each}
  </SettingsSection>

  <SettingsSection title={t('credits.presets')} icon="visualizer" blurb={t('credits.presetsNote')}>
    <SettingRow label={t('credits.presetsYours')} description={t('credits.presetsYoursNote')}>
      {@render page(t('credits.presetsYours'), { from: 'project', name: 'issues' })}
    </SettingRow>
    {#each byTitle as preset (preset.id)}
      <div class="preset">
        <span class="name">{preset.title}</span>
        <span class="by">{t('viz.by', { authors: preset.authors })}</span>
        <span class="published">{preset.file.replace(/\.json$/, '')}</span>
      </div>
    {/each}
  </SettingsSection>

  <SettingsSection title={t('credits.all')} icon="list" blurb={t('credits.allNote')}>
    <div class="filter">
      <input
        type="search"
        spellcheck="false"
        placeholder={t('credits.search')}
        aria-label={t('credits.search')}
        bind:value={query}
      />
      <span class="count" role="status">{credits ? formatNumber(shown.length) : ''}</span>
    </div>
    {#each shown as library (`${library.from} ${library.name} ${library.version}`)}
      {@render entry(library)}
    {:else}
      {#if credits}
        <p>{t('common.nothingMatches', { query: query.trim() })}</p>
      {/if}
    {/each}
  </SettingsSection>
</SettingsPage>

<style>
  p {
    margin: 0;
    /* A measure for the text and not for the box, whose top edge is the line
       between one statement and the next. */
    padding: 11px max(0px, 100% - 70ch) 11px 0;
    font-size: 12.5px;
    color: var(--text-muted);
  }

  .preset {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto;
    gap: 2px 14px;
    padding: 8px 0;
    font-size: 12px;
    color: var(--text-muted);
  }

  .preset .name {
    font-size: 13.5px;
    font-weight: 500;
    color: var(--text);
  }

  .preset .by {
    text-align: right;
  }

  .preset .published {
    grid-column: 1 / -1;
    font-size: 11.5px;
    overflow-wrap: anywhere;
    color: var(--text-faint);
    user-select: text;
  }

  .filter {
    display: flex;
    align-items: center;
    gap: 12px;
    padding-bottom: 12px;
  }

  .count {
    font-size: 12px;
    font-variant-numeric: tabular-nums;
    color: var(--text-faint);
  }

  input {
    flex: 1 1 auto;
    min-width: 0;
    max-width: 320px;
    height: calc(var(--ctl-size) + 4px);
    padding-inline: 10px;
    border: 1px solid var(--border);
    border-radius: var(--r-md);
    background: var(--bg-base);
    color: var(--text);
    font-size: 12.5px;
  }

  input:focus-visible {
    border-color: var(--accent);
    outline: none;
  }

  .open {
    flex: none;
    height: calc(var(--ctl-size) + 4px);
    padding-inline: 12px;
    border: 1px solid var(--border);
    border-radius: var(--r-md);
    background: var(--bg-surface);
    font-size: 12.5px;
    transition: background var(--t-fast) var(--ease-out);
  }

  .open:hover {
    background: var(--bg-hover);
  }
</style>
