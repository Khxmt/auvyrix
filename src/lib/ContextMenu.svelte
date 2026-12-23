<script module lang="ts">
  import type { IconName } from './icons/paths';

  /** One action in a {@link ContextMenu}. In the module script so callers can
   *  import the type beside the component. */
  export interface ContextAction<V extends string> {
    value: V;
    label: string;
    icon?: IconName;
    disabled?: boolean;
    /** Draw a divider above this item — a group boundary, not an item. */
    divider?: boolean;
    /** Shown dimmed at the right: a shortcut, or a one-word hint. */
    hint?: string;
  }
</script>

<script lang="ts" generics="T extends string">
  /** The app's own right-click menu, placed at the pointer.
   *
   *  `Menu.svelte` is a radio choice anchored to a button and
   *  `AddToPlaylistMenu` is one specific action list; this is neither. A
   *  context menu opens *where the pointer is*, not under a trigger, and its
   *  entries are actions on the thing that was right-clicked.
   *
   *  The mechanics are the house pattern: `position: fixed` from client
   *  coordinates so no scroll container or clip can cut it off, portalled to
   *  `<body>` so `--z-popup` competes in the root stacking context rather than
   *  inside whatever surface was clicked, and a capture-phase `pointerdown`
   *  dismissal that swallows the click so dismissing the menu never also
   *  activates the row underneath. See `Menu.svelte` for why each of those is
   *  the way it is.
   *
   *  Placement prefers down-and-right of the pointer, the direction every
   *  platform's context menu opens, and flips on whichever axis runs out of
   *  room. The native WebView2 menu is already suppressed app-wide by
   *  `contextmenu.ts`; this is what takes its place. */

  import { tick } from 'svelte';
  import Icon from './icons/Icon.svelte';

  interface Props {
    /** Client coordinates of the click the menu answers. */
    x: number;
    y: number;
    items: ContextAction<T>[];
    onChoose: (value: T) => void;
    onClose: () => void;
    /** Names the menu for assistive technology. */
    label: string;
    /** Optional heading — what the actions act on. */
    heading?: string;
  }

  let { x, y, items, onChoose, onClose, label, heading }: Props = $props();

  /** Margin kept from the window edge when the menu would run off it. */
  const EDGE = 8;

  let panel = $state<HTMLElement | undefined>(undefined);
  let left = $state(0);
  let top = $state(0);
  /** Hidden until measured: a panel painted at 0,0 for one frame reads as a
   *  flash in the corner of the window. */
  let placed = $state(false);

  /** The element focus came from, so Escape can hand it back. */
  let opener: Element | null = null;

  async function place() {
    if (!panel) return;
    await tick();
    const { offsetWidth: w, offsetHeight: h } = panel;

    // Down-and-right of the pointer, flipping to the other side of it when
    // that would leave the window, and clamped as a last resort for a menu
    // taller than the viewport.
    const right = x + w <= window.innerWidth - EDGE;
    const below = y + h <= window.innerHeight - EDGE;
    left = right ? x : Math.max(EDGE, x - w);
    top = below ? y : Math.max(EDGE, y - h);
    placed = true;
  }

  $effect(() => {
    void x;
    void y;
    void items;
    void place();
  });

  $effect(() => {
    opener = document.activeElement;
    return () => {
      if (opener instanceof HTMLElement && opener.isConnected) opener.focus();
    };
  });

  /** Focus the first enabled action once the panel is on screen, so the menu
   *  is usable from the keyboard the moment it opens (Shift+F10 and the menu
   *  key open it too — they are `contextmenu` events like any other). */
  $effect(() => {
    if (!placed || !panel) return;
    panel.querySelector<HTMLElement>('[role="menuitem"]:not(:disabled)')?.focus();
  });

  function portal(node: HTMLElement) {
    document.body.appendChild(node);
    return () => node.remove();
  }

  // Outside click, the same dismissal as `Menu.svelte`: the press closes the
  // menu and the click completing it is swallowed, so dismissing never also
  // activates whatever was under the pointer.
  $effect(() => {
    function swallow(ev: MouseEvent) {
      window.removeEventListener('pointercancel', cancel, true);
      ev.stopPropagation();
      ev.preventDefault();
    }

    function cancel() {
      window.removeEventListener('click', swallow, true);
    }

    function onPointerDown(e: PointerEvent) {
      const target = e.target;
      if (target instanceof Node && panel?.contains(target)) return;
      window.addEventListener('click', swallow, { capture: true, once: true });
      window.addEventListener('pointercancel', cancel, { capture: true, once: true });
      e.stopPropagation();
      onClose();
    }

    window.addEventListener('pointerdown', onPointerDown, true);
    return () => window.removeEventListener('pointerdown', onPointerDown, true);
  });

  function onKeyDown(e: KeyboardEvent) {
    if (e.key === 'Escape') {
      e.preventDefault();
      e.stopPropagation();
      onClose();
      return;
    }
    if (e.key === 'Tab') {
      onClose();
      return;
    }
    if (!panel || (e.key !== 'ArrowDown' && e.key !== 'ArrowUp')) return;
    const entries = [...panel.querySelectorAll<HTMLElement>('[role="menuitem"]:not(:disabled)')];
    if (entries.length === 0) return;
    const at = entries.indexOf(document.activeElement as HTMLElement);
    const step = e.key === 'ArrowDown' ? 1 : -1;
    const next =
      at < 0
        ? entries[step === 1 ? 0 : entries.length - 1]
        : entries[(at + step + entries.length) % entries.length];
    e.preventDefault();
    next?.focus();
  }
</script>

<svelte:window onresize={onClose} />

<div
  bind:this={panel}
  {@attach portal}
  class="menu"
  class:placed
  role="menu"
  tabindex="-1"
  aria-label={label}
  style:left="{left}px"
  style:top="{top}px"
  onkeydown={onKeyDown}
>
  {#if heading}
    <p class="heading" title={heading}>{heading}</p>
  {/if}
  {#each items as action (action.value)}
    {#if action.divider}
      <div class="sep" aria-hidden="true"></div>
    {/if}
    <button
      class="item"
      role="menuitem"
      disabled={action.disabled}
      onclick={() => onChoose(action.value)}
    >
      {#if action.icon}
        <span class="glyph"><Icon name={action.icon} size={15} /></span>
      {:else}
        <span class="glyph" aria-hidden="true"></span>
      {/if}
      <span class="label">{action.label}</span>
      {#if action.hint}
        <span class="hint">{action.hint}</span>
      {/if}
    </button>
  {/each}
</div>

<style>
  .menu {
    position: fixed;
    z-index: var(--z-popup);
    width: max-content;
    min-width: 212px;
    max-width: 320px;
    padding: 5px;
    display: flex;
    flex-direction: column;
    gap: 1px;
    border: 1px solid var(--border);
    border-radius: var(--r-md);
    background: var(--bg-surface);
    box-shadow: var(--shadow-2);
    opacity: 0;
    /* Grows out of the pointer: the corner nearest the click is the one that
       stays put. */
    transform: scale(0.96);
    transform-origin: top left;
    transition:
      opacity var(--t-fast) var(--ease-out),
      transform var(--t-fast) var(--ease-out);
  }

  .menu.placed {
    opacity: 1;
    transform: none;
  }

  .heading {
    margin: 0;
    padding: 4px 10px 6px;
    font-size: 11.5px;
    color: var(--text-faint);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .item {
    display: flex;
    align-items: center;
    gap: 9px;
    width: 100%;
    padding: 0 10px 0 7px;
    height: max(32px, var(--hit-min));
    border-radius: var(--r-sm);
    background: transparent;
    color: var(--text-muted);
    font-size: 12.5px;
    text-align: left;
    white-space: nowrap;
    transition:
      background var(--t-fast) var(--ease-out),
      color var(--t-fast) var(--ease-out);
  }

  .item:hover:not(:disabled),
  .item:focus-visible {
    background: var(--bg-hover);
    color: var(--text);
    outline: none;
  }

  .item:disabled {
    opacity: 0.45;
  }

  /* A fixed slot whether or not the action has an icon, so the labels of a
     mixed menu still line up. */
  .glyph {
    flex: none;
    display: grid;
    place-items: center;
    width: 16px;
  }

  .label {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .hint {
    flex: none;
    font-size: 11px;
    color: var(--text-faint);
  }

  .sep {
    height: 1px;
    margin: 4px 6px;
    background: var(--border);
  }
</style>
