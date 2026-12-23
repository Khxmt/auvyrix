<script lang="ts">
  /** The list and grid buttons over something that can be shown as either. */

  import { t } from './i18n/index.svelte';
  import Icon from './icons/Icon.svelte';
  import type { LayoutId } from './ipc';

  interface Props {
    value: LayoutId;
    /** Names the pair: what is being shown. */
    label: string;
    onChange: (value: LayoutId) => void;
  }

  let { value, label, onChange }: Props = $props();
</script>

<div class="view-toggle" role="group" aria-label={label}>
  <button
    class="view-btn"
    class:on={value === 'list'}
    aria-pressed={value === 'list'}
    onclick={() => onChange('list')}
    title={t('common.listView')}
  >
    <Icon name="list" size={15} />
    <span>{t('common.list')}</span>
  </button>
  <button
    class="view-btn"
    class:on={value === 'grid'}
    aria-pressed={value === 'grid'}
    onclick={() => onChange('grid')}
    title={t('common.gridView')}
  >
    <Icon name="grid" size={15} />
    <span>{t('common.grid')}</span>
  </button>
</div>

<style>
  .view-toggle {
    flex: none;
    display: inline-flex;
    align-items: center;
    height: calc(var(--ctl-size) + 6px);
    padding: 2px;
    gap: 2px;
    border: 1px solid var(--border);
    border-radius: var(--r-md);
    background: var(--bg-base);
  }

  .view-btn {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    height: 100%;
    padding: 0 10px;
    border-radius: calc(var(--r-md) - 2px);
    font-size: 12px;
    font-weight: 500;
    color: var(--text-muted);
    transition:
      background var(--t-fast) var(--ease-out),
      color var(--t-fast) var(--ease-out);
  }

  .view-btn:hover:not(.on) {
    background: var(--bg-hover);
    color: var(--text);
  }

  .view-btn.on {
    background: var(--bg-selected);
    color: var(--accent);
  }
</style>
