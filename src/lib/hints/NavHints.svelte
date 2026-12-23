<script lang="ts">
  /** A short walk round the window: one thing lit at a time, and a card that
   *  says what it is for.
   *
   *  A step names an element by its `data-hint`. One that is not on screen is
   *  left out — Discover may be hidden from the rail — and the places are
   *  measured again when the window changes size. The box jumps and fades in
   *  rather than sliding, which would animate its position and size. */

  import { t, type MessageKey } from '../i18n/index.svelte';
  import { settings } from '../stores/settings.svelte';

  const STEPS: { anchor: string; title: MessageKey; text: MessageKey }[] = [
    { anchor: 'library', title: 'hints.library.title', text: 'hints.library.text' },
    { anchor: 'discover', title: 'hints.discover.title', text: 'hints.discover.text' },
    { anchor: 'search', title: 'hints.search.title', text: 'hints.search.text' },
    { anchor: 'playing', title: 'hints.playing.title', text: 'hints.playing.text' },
    { anchor: 'mini', title: 'hints.mini.title', text: 'hints.mini.text' },
    { anchor: 'settings', title: 'hints.settings.title', text: 'hints.settings.text' }
  ];

  /** Between the lit thing and the card, and from either to the window's edge. */
  const GAP = 12;
  /** How far the light reaches past the thing it is on. */
  const REACH = 4;

  let index = $state(0);
  let innerWidth = $state(0);
  let innerHeight = $state(0);
  let cardWidth = $state(0);
  let cardHeight = $state(0);
  let nextButton = $state<HTMLButtonElement | undefined>(undefined);
  let card = $state<HTMLDivElement | undefined>(undefined);

  function find(anchor: string): Element | null {
    const element = document.querySelector(`[data-hint="${anchor}"]`);
    const box = element?.getBoundingClientRect();
    return box && box.width > 0 && box.height > 0 ? element : null;
  }

  const steps = $derived.by(() => {
    void innerWidth;
    return STEPS.filter((step) => find(step.anchor) !== null);
  });
  const step = $derived(steps[Math.min(index, steps.length - 1)]);
  const last = $derived(index >= steps.length - 1);

  const box = $derived.by(() => {
    void innerWidth;
    void innerHeight;
    const element = step ? find(step.anchor) : null;
    if (!element) return null;
    // A rail taller than the window scrolls, and Settings is at its foot.
    element.scrollIntoView({ block: 'nearest' });
    const at = element.getBoundingClientRect();
    // Kept inside the window, or a thing at its edge loses a side of its ring.
    const left = Math.max(1, at.left - REACH);
    const top = Math.max(1, at.top - REACH);
    return {
      left,
      top,
      width: Math.min(innerWidth - 1, at.right + REACH) - left,
      height: Math.min(innerHeight - 1, at.bottom + REACH) - top
    };
  });

  /** Beside a tall thing if there is room there, else under it, else over it. */
  const place = $derived.by(() => {
    if (!box) return { left: GAP, top: GAP };
    const keep = (at: number, size: number, room: number) =>
      Math.max(GAP, Math.min(at, room - size - GAP));
    const right = box.left + box.width + GAP;
    if (box.left < innerWidth / 4 && right + cardWidth + GAP <= innerWidth) {
      return { left: right, top: keep(box.top, cardHeight, innerHeight) };
    }
    const under = box.top + box.height + GAP;
    const top = under + cardHeight + GAP <= innerHeight ? under : box.top - cardHeight - GAP;
    return {
      left: keep(box.left, cardWidth, innerWidth),
      top: keep(top, cardHeight, innerHeight)
    };
  });

  $effect(() => {
    const opener = document.activeElement;
    nextButton?.focus();
    return () => {
      if (opener instanceof HTMLElement && opener.isConnected) opener.focus();
    };
  });

  function portal(node: HTMLElement) {
    document.body.appendChild(node);
    return () => node.remove();
  }

  const end = () => settings.setHintsDone(true);
  const next = () => (last ? end() : (index += 1));
  const back = () => (index = Math.max(0, index - 1));

  function onKeyDown(event: KeyboardEvent) {
    if (event.key === 'Escape') end();
    else if (event.key === 'ArrowRight') next();
    else if (event.key === 'ArrowLeft') back();
    else if (event.key === 'Tab') {
      const buttons = [...(card?.querySelectorAll('button') ?? [])];
      const at = buttons.indexOf(document.activeElement as HTMLButtonElement);
      const to = at + (event.shiftKey ? -1 : 1);
      buttons[(to + buttons.length) % buttons.length]?.focus();
    } else return;
    event.preventDefault();
    event.stopPropagation();
  }
</script>

<svelte:window bind:innerWidth bind:innerHeight />

<!-- Covers everything, so a click cannot land on what is only being pointed
     at. The title bar is under it too, so the window is moved by this. -->
<div class="cover" {@attach portal} data-tauri-drag-region>
  {#key index}
    {#if box}
      <div
        class="light"
        style:left="{box.left}px"
        style:top="{box.top}px"
        style:width="{box.width}px"
        style:height="{box.height}px"
      ></div>
    {:else}
      <div class="light none"></div>
    {/if}
  {/key}

  {#if step}
    <div
      bind:this={card}
      bind:offsetWidth={cardWidth}
      bind:offsetHeight={cardHeight}
      class="card"
      style:left="{place.left}px"
      style:top="{place.top}px"
      role="dialog"
      aria-modal="true"
      aria-labelledby="hint-title"
      aria-describedby="hint-text"
      tabindex="-1"
      onkeydown={onKeyDown}
    >
      <div class="words" aria-live="polite">
        <h2 id="hint-title">{t(step.title)}</h2>
        <p id="hint-text">{t(step.text)}</p>
      </div>
      <footer>
        <span class="count">
          {t('hints.count', { step: index + 1, total: steps.length })}
        </span>
        {#if !last}
          <button class="act quiet" onclick={end}>{t('hints.skip')}</button>
        {/if}
        {#if index > 0}
          <button class="act" onclick={back}>{t('common.back')}</button>
        {/if}
        <button bind:this={nextButton} class="act primary" onclick={next}>
          {last ? t('hints.done') : t('hints.next')}
        </button>
      </footer>
    </div>
  {/if}
</div>

<style>
  .cover {
    position: fixed;
    inset: 0;
    z-index: calc(var(--z-popup) + 10);
    overflow: hidden;
    animation: fade var(--t-med) var(--ease-out);
  }

  /* The dark is the shadow of the light, so there is one hole in it and it
     needs no drawing. */
  .light {
    position: absolute;
    border: 2px solid var(--accent);
    border-radius: var(--r-md);
    box-shadow: 0 0 0 200vmax rgb(0 0 0 / 0.6);
    pointer-events: none;
    animation: fade var(--t-med) var(--ease-out);
  }

  .light.none {
    border: 0;
  }

  .card {
    position: absolute;
    display: flex;
    flex-direction: column;
    gap: 14px;
    width: min(320px, calc(100vw - 24px));
    padding: 16px;
    border: 1px solid var(--border-strong);
    border-radius: var(--r-lg);
    background: var(--bg-elevated);
    box-shadow: var(--shadow-3);
  }

  h2 {
    font-size: 15px;
  }

  p {
    margin: 5px 0 0;
    font-size: 12.5px;
    line-height: 1.5;
    color: var(--text-muted);
  }

  footer {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .count {
    margin-inline-end: auto;
    font-size: 12px;
    font-variant-numeric: tabular-nums;
    color: var(--text-muted);
  }

  .act {
    height: 30px;
    padding-inline: 12px;
    border: 1px solid var(--border);
    border-radius: var(--r-sm);
    background: var(--bg-surface);
    font-size: 12.5px;
    white-space: nowrap;
  }

  .act:hover {
    background: var(--bg-hover);
  }

  .quiet {
    border-color: transparent;
    background: none;
    color: var(--text-muted);
  }

  .primary,
  .primary:hover {
    border-color: transparent;
    background: var(--accent);
    color: var(--on-accent);
    font-weight: 600;
  }

  @keyframes fade {
    from {
      opacity: 0;
    }
  }
</style>
