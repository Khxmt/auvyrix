<script lang="ts">
  /** A confirmation prompt for an action that clears or deletes a whole list.
   *
   *  A small modal card on a scrim, portalled to `<body>` so it paints above
   *  every page layer and popup the same way `Menu` does. The dialog does not
   *  perform the action itself: the caller owns the command (and its busy /
   *  error state) and closes the dialog by unmounting it, so the destructive
   *  path stays in the view that already knows how to recover from failure.
   *
   *  Focus starts on Cancel, not Confirm — a stray Enter should not delete a
   *  playlist — and returns to the trigger when the dialog closes. Escape and
   *  a click on the scrim cancel while idle; both are ignored while the
   *  request is in flight. */

  import { t } from './i18n/index.svelte';
  import Icon from './icons/Icon.svelte';

  interface Props {
    title: string;
    message: string;
    confirmLabel: string;
    cancelLabel?: string;
    busy?: boolean;
    error?: string | null;
    onConfirm: () => void;
    onCancel: () => void;
  }

  let {
    title,
    message,
    confirmLabel,
    cancelLabel = t('common.cancel'),
    busy = false,
    error = null,
    onConfirm,
    onCancel
  }: Props = $props();

  let cancelButton = $state<HTMLButtonElement | undefined>(undefined);
  let confirmButton = $state<HTMLButtonElement | undefined>(undefined);

  $effect(() => {
    const opener = document.activeElement;
    cancelButton?.focus();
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
      if (!busy) onCancel();
      return;
    }
    if (event.key !== 'Tab') return;
    const cancel = cancelButton;
    const confirm = confirmButton;
    if (!cancel || !confirm) return;
    if (event.shiftKey && document.activeElement === cancel) {
      event.preventDefault();
      confirm.focus();
    } else if (!event.shiftKey && document.activeElement === confirm) {
      event.preventDefault();
      cancel.focus();
    }
  }
</script>

<div
  class="overlay"
  {@attach portal}
  role="presentation"
  onclick={(event) => {
    if (event.target === event.currentTarget && !busy) onCancel();
  }}
>
  <div
    class="card"
    role="alertdialog"
    aria-modal="true"
    aria-labelledby="confirm-dialog-title"
    aria-describedby="confirm-dialog-message"
    tabindex="-1"
    onkeydown={onKeyDown}
  >
    <div class="head">
      <span class="badge" aria-hidden="true">
        <Icon name="warning" size={18} />
      </span>
      <h2 id="confirm-dialog-title">{title}</h2>
    </div>
    <p id="confirm-dialog-message">{message}</p>
    {#if error}
      <p class="error" role="alert">{error}</p>
    {/if}
    <div class="actions">
      <button bind:this={cancelButton} class="act" disabled={busy} onclick={onCancel}>
        {cancelLabel}
      </button>
      <button
        bind:this={confirmButton}
        class="act danger"
        disabled={busy}
        onclick={onConfirm}
      >
        {busy ? t('common.working') : confirmLabel}
      </button>
    </div>
  </div>
</div>

<style>
  .overlay {
    position: fixed;
    inset: 0;
    z-index: calc(var(--z-popup) + 10);
    display: grid;
    place-items: center;
    padding: 24px;
    background: rgb(0 0 0 / 0.46);
    animation: fade var(--t-fast) var(--ease-out);
  }

  .card {
    width: min(420px, 100%);
    padding: 18px;
    display: flex;
    flex-direction: column;
    gap: 10px;
    border: 1px solid var(--border);
    border-radius: var(--r-lg);
    background: var(--bg-elevated);
    box-shadow: var(--shadow-3);
    color: var(--text);
    animation: rise var(--t-fast) var(--ease-out);
  }

  .head {
    display: flex;
    align-items: center;
    gap: 10px;
  }

  .badge {
    flex: none;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 30px;
    height: 30px;
    border-radius: var(--r-full);
    background: color-mix(in oklab, var(--danger) 15%, transparent);
    color: var(--danger);
  }

  h2 {
    margin: 0;
    font-family: var(--font-display);
    font-size: 16px;
  }

  p {
    margin: 0;
    font-size: 12.5px;
    line-height: 1.5;
    color: var(--text-muted);
  }

  .error {
    padding: 8px 10px;
    border-radius: var(--r-sm);
    background: color-mix(in oklab, var(--danger) 14%, transparent);
    color: var(--danger);
    font-size: 12px;
  }

  .actions {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
    margin-top: 6px;
  }

  .act {
    height: var(--ctl-size);
    padding-inline: 14px;
    border: 1px solid var(--border);
    border-radius: var(--r-md);
    background: var(--bg-surface);
    color: var(--text);
    font-size: 12.5px;
    transition:
      background var(--t-fast) var(--ease-out),
      color var(--t-fast) var(--ease-out);
  }

  .act:hover:not(:disabled) {
    background: var(--bg-hover);
  }

  .act:disabled {
    opacity: 0.5;
  }

  .act.danger {
    border-color: color-mix(in oklab, var(--danger) 42%, var(--border));
    color: var(--danger);
  }

  .act.danger:hover:not(:disabled) {
    background: color-mix(in oklab, var(--danger) 14%, transparent);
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
