<script lang="ts">
  /** The country the clock is set to, and which of its time zones.
   *
   *  The list opens under the button, in the flow, so there is nothing to place
   *  or to clip in a window this can be small in. It is a combobox to assistive
   *  technology: the focus stays in the search field and the arrows move the
   *  option it points at. */

  import { tick } from 'svelte';
  import Flag from '../Flag.svelte';
  import Icon from '../icons/Icon.svelte';
  import { language, t } from '../i18n/index.svelte';
  import { defaultZone, REGIONS, regionName, systemRegion, zoneName, zonesOf } from '../region';
  import { clock } from '../stores/clock.svelte';
  import { settings } from '../stores/settings.svelte';
  import Select from './Select.svelte';

  let open = $state(false);
  let query = $state('');
  let active = $state(0);
  let trigger = $state<HTMLButtonElement | undefined>(undefined);
  let list = $state<HTMLUListElement | undefined>(undefined);
  const id = $props.id();

  interface Choice {
    /** Null follows Windows. */
    region: string | null;
    flag: string;
    name: string;
  }

  /** Lower case and without accents, so "cote" finds Côte d’Ivoire. */
  const plain = (text: string) =>
    text.normalize('NFD').replace(/\p{Diacritic}/gu, '').toLowerCase();

  const windows = systemRegion();

  const countries = $derived.by(() => {
    const collator = new Intl.Collator(language());
    return REGIONS.map((region) => ({
      region,
      flag: region,
      name: regionName(region, language()),
      // A country can also be asked for by its English name or its code.
      words: [regionName(region, language()), regionName(region, 'en-US'), region].map(plain)
    })).sort((a, b) => collator.compare(a.name, b.name));
  });

  const choices = $derived.by((): Choice[] => {
    const words = plain(query.trim());
    if (words !== '') {
      return countries.filter((country) => country.words.some((word) => word.includes(words)));
    }
    const follow = {
      region: null,
      flag: windows,
      name: t('general.sameAsWindows', { region: regionName(windows, language()) })
    };
    return [follow, ...countries];
  });

  const zones = $derived.by(() => {
    const all = zonesOf(clock.region);
    return all.includes(clock.zone) ? all : [clock.zone, ...all];
  });

  function reveal() {
    list?.querySelector('[aria-selected="true"]')?.scrollIntoView({ block: 'nearest' });
  }

  function show() {
    query = '';
    active = Math.max(0, choices.findIndex((choice) => choice.region === settings.region));
    open = true;
    void tick().then(reveal);
  }

  function hide() {
    open = false;
    trigger?.focus();
  }

  function choose(choice: Choice | undefined) {
    if (!choice) return;
    const { region } = choice;
    settings.setRegion(region, region === null ? null : defaultZone(region, clock.now));
    hide();
  }

  function onKeyDown(event: KeyboardEvent) {
    if (event.key === 'Escape') hide();
    else if (event.key === 'Enter') choose(choices[active]);
    else if (event.key === 'ArrowDown') active = Math.min(active + 1, choices.length - 1);
    else if (event.key === 'ArrowUp') active = Math.max(active - 1, 0);
    else return;
    event.preventDefault();
    // Escape would otherwise also leave the Settings page this may be on.
    event.stopPropagation();
    void tick().then(reveal);
  }

  const focus = (node: HTMLElement) => node.focus();
</script>

<div class="region">
  <button
    bind:this={trigger}
    type="button"
    class="current"
    aria-expanded={open}
    aria-label={t('general.regionIs', { region: regionName(clock.region, language()) })}
    onclick={() => (open ? hide() : show())}
  >
    <Flag region={clock.region} />
    <span class="truncate">{regionName(clock.region, language())}</span>
    <span class="chevron" class:open><Icon name="chevronDown" size={14} /></span>
  </button>

  {#if open}
    <div class="panel">
      <label class="search">
        <Icon name="search" size={14} />
        <input
          type="text"
          role="combobox"
          aria-expanded="true"
          aria-controls="{id}-list"
          aria-activedescendant={choices[active] ? `${id}-${active}` : undefined}
          aria-label={t('general.searchRegion')}
          placeholder={t('general.searchRegion')}
          spellcheck="false"
          autocomplete="off"
          bind:value={query}
          oninput={() => (active = 0)}
          onkeydown={onKeyDown}
          {@attach focus}
        />
      </label>
      <ul bind:this={list} id="{id}-list" role="listbox" aria-label={t('general.region')}>
        {#each choices as choice, i (choice.region ?? 'windows')}
          <!-- The keys are the search field's, which keeps the focus. -->
          <!-- svelte-ignore a11y_click_events_have_key_events -->
          <li
            id="{id}-{i}"
            role="option"
            aria-selected={i === active}
            class:active={i === active}
            onclick={() => choose(choice)}
          >
            <Flag region={choice.flag} />
            <span class="truncate">{choice.name}</span>
            {#if choice.region === settings.region}
              <span class="tick"><Icon name="check" size={14} /></span>
            {/if}
          </li>
        {/each}
      </ul>
      {#if choices.length === 0}
        <p class="none">{t('common.nothingMatches', { query: query.trim() })}</p>
      {/if}
    </div>
  {/if}

  {#if zones.length > 1}
    <div class="zone">
      <span>{t('general.timeZone')}</span>
      <Select
        value={clock.zone}
        options={zones.map((zone) => ({ value: zone, label: zoneName(zone, clock.now) }))}
        onChange={(zone) => settings.setRegion(clock.region, zone)}
        label={t('general.timeZone')}
      />
    </div>
  {/if}
</div>

<style>
  .region {
    display: flex;
    flex-direction: column;
    gap: 8px;
    width: 100%;
    min-width: 0;
  }

  .current {
    display: flex;
    align-items: center;
    gap: 11px;
    min-width: 0;
    padding: 10px 12px;
    border: 1px solid var(--border);
    border-radius: var(--r-md);
    background: var(--bg-base);
    font-size: 13.5px;
    font-weight: 500;
    text-align: start;
    transition: background var(--t-fast) var(--ease-out);
  }

  .current:hover {
    background: var(--bg-hover);
  }

  .chevron {
    margin-inline-start: auto;
    color: var(--text-faint);
    transition: rotate var(--t-fast) var(--ease-out);
  }

  .chevron.open {
    rotate: 180deg;
  }

  .panel {
    border: 1px solid var(--border);
    border-radius: var(--r-md);
    background: var(--bg-base);
    overflow: hidden;
  }

  .search {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 0 12px;
    border-bottom: 1px solid var(--border);
    color: var(--text-faint);
  }

  input {
    flex: 1;
    min-width: 0;
    height: 36px;
    border: 0;
    outline: none;
    background: none;
    color: var(--text);
    font-size: 13px;
    user-select: text;
  }

  ul {
    max-height: 212px;
    margin: 0;
    padding: 4px;
    overflow-y: auto;
    list-style: none;
  }

  li {
    display: flex;
    align-items: center;
    gap: 11px;
    height: 34px;
    padding-inline: 8px;
    border-radius: var(--r-sm);
    font-size: 13px;
    cursor: pointer;
    /* 250 rows, of which six are on screen. */
    content-visibility: auto;
    contain-intrinsic-height: 34px;
  }

  li:hover {
    background: var(--bg-hover);
  }

  li.active {
    background: var(--bg-selected);
  }

  .tick {
    margin-inline-start: auto;
    color: var(--accent);
  }

  .none {
    margin: 0;
    padding: 4px 12px 14px;
    font-size: 12.5px;
    color: var(--text-muted);
  }

  .zone {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 6px 12px;
    font-size: 12.5px;
    color: var(--text-muted);
  }
</style>
