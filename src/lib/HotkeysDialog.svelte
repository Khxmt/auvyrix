<script lang="ts">
  /** The keyboard shortcuts, listed from the table that implements them.
   *
   *  A modal like the others: portalled to `<body>`, closed by Escape, its
   *  button or a click on the scrim, and it hands the focus back. Close is its
   *  only control, so Tab has nowhere to go and the arrow keys scroll. */

  import { t } from './i18n/index.svelte';
  import Icon from './icons/Icon.svelte';
  import { HOTKEY_GROUPS, mainHotkeys } from './hotkeys';

  interface Props {
    onClose: () => void;
  }

  let { onClose }: Props = $props();

  const groups = $derived(
    HOTKEY_GROUPS.map((name) => ({
      name,
      // A key whose page is hidden from the rail does nothing, so it is not listed.
      hotkeys: mainHotkeys.filter((h) => h.group === name && h.when?.() !== false)
    }))
  );

  let closeButton = $state<HTMLButtonElement | undefined>(undefined);

  $effect(() => {
    const opener = document.activeElement;
    closeButton?.focus();
    return () => {
      if (opener instanceof HTMLElement && opener.isConnected) opener.focus();
    };
  });

  function portal(node: HTMLElement) {
    document.body.appendChild(node);
    return () => node.remove();
  }

  function onKeyDown(event: KeyboardEvent) {
    if (event.key === 'Escape') {
      event.preventDefault();
      event.stopPropagation();
      onClose();
    } else if (event.key === 'Tab') {
      event.preventDefault();
    }
  }
</script>

<div
  class="overlay"
  {@attach portal}
  role="presentation"
  onclick={(event) => {
    if (event.target === event.currentTarget) onClose();
  }}
>
  <div
    class="card"
    role="dialog"
    aria-modal="true"
    aria-labelledby="hotkeys-title"
    tabindex="-1"
    onkeydown={onKeyDown}
  >
    <header class="head">
      <h2 id="hotkeys-title">{t('hotkeys.title')}</h2>
      <button bind:this={closeButton} class="close" onclick={onClose} aria-label={t('common.close')}>
        <Icon name="close" size={16} />
      </button>
    </header>

    <div class="groups">
      {#each groups as group (group.name)}
        <section>
          <h3>{t(group.name)}</h3>
          <dl>
            {#each group.hotkeys as hotkey (hotkey.label)}
              <div class="line">
                <dt>{t(hotkey.label, { n: hotkey.n ?? 0 })}</dt>
                <dd>
                  {#each hotkey.caps as combo, i (i)}
                    <span class="combo">
                      {#each combo as cap (cap)}<kbd>{cap}</kbd>{/each}
                    </span>
                  {/each}
                </dd>
              </div>
            {/each}
          </dl>
        </section>
      {/each}
    </div>

    <p class="note">
      {t('hotkeys.note')}
    </p>
  </div>
</div>

<style>
  .overlay {
    position: fixed;
    inset: 0;
    z-index: calc(var(--z-popup) + 10);
    display: grid;
    grid-template: minmax(0, 1fr) / minmax(0, 1fr);
    place-items: center;
    padding: 24px;
    background: rgb(0 0 0 / 0.46);
    animation: fade var(--t-fast) var(--ease-out);
  }

  .card {
    width: min(760px, 100%);
    max-height: 100%;
    overflow-y: auto;
    padding: 0 20px 18px;
    border: 1px solid var(--border);
    border-radius: var(--r-lg);
    background: var(--bg-elevated);
    box-shadow: var(--shadow-3);
    color: var(--text);
    animation: rise var(--t-fast) var(--ease-out);
  }

  /* Stays put while the list scrolls, so the way out is always on screen. */
  .head {
    position: sticky;
    top: 0;
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding-block: 14px 10px;
    background: var(--bg-elevated);
  }

  h2 {
    font-size: 16px;
  }

  .close {
    display: grid;
    place-items: center;
    width: 28px;
    height: 28px;
    border-radius: var(--r-sm);
    color: var(--text-muted);
  }

  .close:hover {
    background: var(--bg-hover);
    color: var(--text);
  }

  .groups {
    columns: 300px 2;
    column-gap: 32px;
  }

  section {
    break-inside: avoid;
    padding-bottom: 16px;
  }

  h3 {
    padding-bottom: 4px;
    font-size: 12px;
    color: var(--text-faint);
  }

  dl {
    margin: 0;
  }

  .line {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 14px;
    min-height: 28px;
    font-size: 12.5px;
  }

  dt {
    color: var(--text-muted);
  }

  dd {
    flex: none;
    display: flex;
    gap: 8px;
    margin: 0;
  }

  .combo {
    display: flex;
    gap: 3px;
  }

  kbd {
    min-width: 22px;
    padding: 1px 6px;
    border: 1px solid var(--border-strong);
    border-radius: var(--r-xs);
    background: var(--bg-surface);
    font-family: inherit;
    font-size: 11.5px;
    text-align: center;
  }

  .note {
    margin: 0;
    font-size: 12px;
    color: var(--text-faint);
  }

  @keyframes fade {
    from {
      opacity: 0;
    }
  }

  @keyframes rise {
    from {
      opacity: 0;
      transform: translateY(6px) scale(0.98);
    }
  }
</style>
