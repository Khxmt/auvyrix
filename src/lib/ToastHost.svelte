<script lang="ts">
  /** Floating notifications.
   *
   *  A fixed stack at the bottom right, portalled to `<body>` so it paints over
   *  the shell and the full-screen player alike without joining either one's
   *  stacking context. Surfaces and type come from theme tokens and radii from
   *  skin tokens, so every skin and both themes get the same readable toast
   *  without a theme-specific rule. The stack itself ignores pointer events;
   *  only a toast answers hover or a click on its dismiss key, so it never
   *  blocks the controls underneath.
   *
   *  Hovering or focusing a toast pauses its countdown in the store, and the
   *  matching `pause`/`resume` pair keeps the timer honest when the pointer
   *  leaves or focus moves to another element. */

  import { t } from './i18n/index.svelte';
  import Icon from './icons/Icon.svelte';
  import { toast, type ToastTone } from './stores/toast.svelte';
  import { ui } from './stores/ui.svelte';
  import type { IconName } from './icons/paths';

  const GLYPHS: Record<ToastTone, IconName> = {
    success: 'check',
    info: 'info',
    warning: 'warning',
    error: 'warning'
  };

  function portal(node: HTMLElement) {
    document.body.appendChild(node);
    return () => node.remove();
  }

  function onFocusOut(event: FocusEvent & { currentTarget: HTMLDivElement }, id: number) {
    const next = event.relatedTarget;
    if (next instanceof Node && event.currentTarget.contains(next)) return;
    toast.resume(id);
  }
</script>

<div
  class="toasts"
  class:player-open={ui.playerOpen}
  {@attach portal}
  aria-label={t('toast.region')}
>
  {#each toast.items as item (item.id)}
    <div
      class="toast"
      data-tone={item.tone}
      role={item.tone === 'error' || item.tone === 'warning' ? 'alert' : 'status'}
      aria-live={item.tone === 'error' || item.tone === 'warning' ? 'assertive' : 'polite'}
      onpointerenter={() => toast.pause(item.id)}
      onpointerleave={() => toast.resume(item.id)}
      onfocusin={() => toast.pause(item.id)}
      onfocusout={(event) => onFocusOut(event, item.id)}
    >
      <span class="glyph" aria-hidden="true">
        <Icon name={GLYPHS[item.tone]} size={14} weight={1.6} />
      </span>
      <p class="message">{item.message}</p>
      <button
        type="button"
        class="dismiss"
        onclick={() => toast.dismiss(item.id)}
        aria-label={t('toast.dismiss')}
        title={t('common.dismiss')}
      >
        <Icon name="close" size={13} weight={1.6} />
      </button>
    </div>
  {/each}
</div>

<style>
  .toasts {
    position: fixed;
    /* Above popup menus and confirmation dialogs: a toast raised by a menu
       action or while a prompt is up must not hide behind it. */
    z-index: calc(var(--z-popup) + 20);
    right: 16px;
    bottom: calc(var(--nowplaying-h) + 14px);
    width: min(360px, calc(100vw - 32px));
    display: flex;
    flex-direction: column;
    align-items: stretch;
    gap: 8px;
    pointer-events: none;
  }

  /* The bar is hidden while the player is up, so the toast stack drops to the
     window's own bottom edge instead of reserving space for it. */
  .toasts.player-open {
    bottom: 16px;
  }

  .toast {
    pointer-events: auto;
    display: flex;
    align-items: flex-start;
    gap: 9px;
    padding: 9px 8px 9px 10px;
    border: 1px solid var(--border-strong);
    border-radius: var(--r-md);
    background: var(--bg-elevated);
    color: var(--text);
    box-shadow: var(--shadow-3);
    font-size: 12.5px;
    line-height: 1.4;
    animation: toast-in var(--t-med) var(--ease-out);
  }

  .glyph {
    flex: none;
    display: grid;
    place-items: center;
    width: 24px;
    height: 24px;
    border-radius: var(--r-sm);
    background: color-mix(in oklab, var(--accent) 16%, transparent);
    color: var(--accent);
  }

  .toast[data-tone='success'] .glyph {
    background: color-mix(in oklab, var(--success) 16%, transparent);
    color: var(--success);
  }

  .toast[data-tone='warning'] .glyph {
    background: color-mix(in oklab, var(--warning) 18%, transparent);
    color: var(--warning);
  }

  .toast[data-tone='error'] .glyph {
    background: color-mix(in oklab, var(--danger) 16%, transparent);
    color: var(--danger);
  }

  .message {
    flex: 1;
    min-width: 0;
    margin: 2px 0 0;
    overflow-wrap: anywhere;
    user-select: text;
  }

  .dismiss {
    flex: none;
    display: grid;
    place-items: center;
    width: 22px;
    height: 22px;
    margin-top: 1px;
    border-radius: var(--r-sm);
    color: var(--text-faint);
    transition:
      background var(--t-fast) var(--ease-out),
      color var(--t-fast) var(--ease-out);
  }

  .dismiss:hover {
    background: var(--bg-hover);
    color: var(--text);
  }

  @keyframes toast-in {
    from {
      opacity: 0;
      transform: translateY(8px) scale(0.98);
    }
  }
</style>
