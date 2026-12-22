<script lang="ts">
  /** One part of the DSP panel, on a pane of glass over the player.
   *
   *  The controls are `DspPanel`'s — this is only the pane, and what a dialog
   *  owes: focus goes in, Tab stays in, Escape and a click outside leave, and
   *  focus goes back to the key that opened it.
   *
   *  See-through on purpose, where the app's other dialogs are opaque. Those
   *  ask a question; this one is adjusted against the music, so the deck stays
   *  readable behind it: a light scrim, and a card that blurs what it covers
   *  instead of hiding it. Portalled to `<body>` for the reason `Menu.svelte`
   *  is — `--z-popup` only means anything in the root stacking context.
   *
   *  `section` is read live, but the caller mounts one of these per opening.
   */

  import DspPanel from './DspPanel.svelte';

  interface Props {
    section: 'eq' | 'sound';
    /** Must be a stable function: the player re-renders on every engine tick. */
    onClose: () => void;
  }

  let { section, onClose }: Props = $props();

  const titleId = 'dsp-modal-title';

  let card = $state<HTMLDivElement | undefined>(undefined);

  // The card itself takes focus, not its first control: the first control is
  // the master switch, and a stray Space should not take the chain out.
  $effect(() => {
    const opener = document.activeElement;
    card?.focus();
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
      return;
    }
    if (event.key !== 'Tab' || !card) return;
    // Knobs and faders are `role="slider"` on a div, so they are found by
    // their tabindex. Anything at -1 is not a stop: a disabled knob, or the
    // unselected options of a segmented control, one of which would otherwise
    // be taken for the last control and let Tab out of the dialog.
    const focusables = [
      ...card.querySelectorAll<HTMLElement>(
        'button:not([disabled]), select:not([disabled]), [tabindex="0"]'
      )
    ].filter((el) => el.tabIndex >= 0 && el.getClientRects().length > 0);
    const first = focusables[0];
    const last = focusables.at(-1);
    if (!first || !last) return;
    const at = document.activeElement;
    if (event.shiftKey && (at === first || at === card)) {
      event.preventDefault();
      last.focus();
    } else if (!event.shiftKey && at === last) {
      event.preventDefault();
      first.focus();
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
  onkeydown={onKeyDown}
>
  <div
    bind:this={card}
    class="card"
    class:eq={section === 'eq'}
    role="dialog"
    aria-modal="true"
    aria-labelledby={titleId}
    tabindex="-1"
  >
    <DspPanel compact {section} {titleId} {onClose} />
  </div>
</div>

<style>
  .overlay {
    position: fixed;
    inset: 0;
    z-index: calc(var(--z-popup) + 10);
    display: grid;
    /* `minmax(0, …)` so a card wider than the window shrinks to it instead of
       widening the track. */
    grid-template-columns: minmax(0, 1fr);
    place-items: center;
    padding: 24px;
  }

  /* The scrim is a layer of its own rather than the overlay's background.
     An element with opacity below 1 is the backdrop its descendants blur
     against, so fading the overlay would leave the card blurring nothing
     until the fade ended and then snapping to glass. */
  .overlay::before {
    content: "";
    position: absolute;
    inset: 0;
    z-index: -1;
    background: rgb(0 0 0 / 0.28);
    pointer-events: none;
    animation: fade var(--t-fast) var(--ease-out);
  }

  .card {
    width: min(700px, 100%);
    max-height: calc(100vh - 48px);
    overflow-x: hidden;
    overflow-y: auto;
    padding: 16px;
    border: 1px solid var(--border-strong);
    border-radius: var(--r-lg);
    background: var(--bg-glass);
    /* Static, never animated. */
    backdrop-filter: blur(22px) saturate(1.35);
    box-shadow: var(--shadow-3);
    color: var(--text);
    outline: none;
    animation: rise var(--t-fast) var(--ease-out);
  }

  .card.eq {
    width: min(760px, 100%);
  }

  @media (width < 560px) {
    .overlay {
      padding: 12px;
    }

    .card {
      max-height: calc(100vh - 24px);
      padding: 12px;
    }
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
