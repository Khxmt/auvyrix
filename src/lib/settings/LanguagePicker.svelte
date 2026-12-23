<script lang="ts">
  /** The interface language, each in its own words with its flag beside it. */

  import Flag from '../Flag.svelte';
  import Icon from '../icons/Icon.svelte';
  import { LANGUAGES, language, t } from '../i18n/index.svelte';
  import { settings } from '../stores/settings.svelte';

  let group = $state<HTMLDivElement | undefined>(undefined);

  /** Selection follows focus, as it does for the skins: it applies at once and
   *  can be undone with the other arrow. */
  function onKeyDown(event: KeyboardEvent) {
    const forward = event.key === 'ArrowRight' || event.key === 'ArrowDown';
    if (!forward && event.key !== 'ArrowLeft' && event.key !== 'ArrowUp') return;
    event.preventDefault();
    const at = LANGUAGES.findIndex((option) => option.id === language());
    const next = LANGUAGES[(at + (forward ? 1 : -1) + LANGUAGES.length) % LANGUAGES.length];
    if (!next) return;
    settings.setLanguage(next.id);
    queueMicrotask(() => group?.querySelector<HTMLElement>('[aria-checked="true"]')?.focus());
  }
</script>

<div
  bind:this={group}
  class="languages"
  role="radiogroup"
  aria-label={t('general.language')}
  tabindex="-1"
  onkeydown={onKeyDown}
>
  {#each LANGUAGES as option (option.id)}
    {@const chosen = option.id === language()}
    <button
      type="button"
      role="radio"
      aria-checked={chosen}
      tabindex={chosen ? 0 : -1}
      lang={option.id}
      class:chosen
      onclick={() => settings.setLanguage(option.id)}
    >
      <Flag region={option.flag} width={30} />
      <span class="truncate">{option.name}</span>
      <span class="tick">{#if chosen}<Icon name="check" size={15} />{/if}</span>
    </button>
  {/each}
</div>

<style>
  .languages {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(170px, 1fr));
    gap: 8px;
    width: 100%;
  }

  button {
    display: flex;
    align-items: center;
    gap: 11px;
    min-width: 0;
    padding: 11px 12px;
    border: 1px solid var(--border);
    border-radius: var(--r-md);
    background: var(--bg-base);
    font-size: 13.5px;
    font-weight: 500;
    text-align: start;
    transition: background var(--t-fast) var(--ease-out);
  }

  button:hover {
    background: var(--bg-hover);
  }

  .chosen {
    border-color: var(--accent);
    background: var(--accent-soft);
  }

  .tick {
    width: 15px;
    margin-inline-start: auto;
    color: var(--accent);
  }
</style>
