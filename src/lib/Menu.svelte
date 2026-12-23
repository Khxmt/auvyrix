<script module lang="ts">
  /** One choice in a {@link Menu}. In the module script so callers can import
   *  the type alongside the component. */
  export interface MenuItem<V extends string> {
    value: V;
    label: string;
  }
</script>

<script lang="ts" generics="T extends string">
  /** A small popup menu anchored to the button that opened it.
   *
   *  Used by the transport's repeat and shuffle controls, where the choice is
   *  a mode rather than an on/off: a cycle button would leave the user pressing
   *  it to find out what the third state was.
   *
   *  **Why `position: fixed`.** The player screen's transport sits inside
   *  `<main>`, which is `overflow: hidden` so the full-screen player can cover
   *  the content area. An absolutely positioned menu in there is clipped at the
   *  edge of the frame. Placing it from the trigger's viewport rect escapes
   *  every scroll container and clip between the two, which is also what lets
   *  the same component serve the now-playing bar at the bottom of the window.
   *
   *  **Why it is portalled to `<body>`.** `position: fixed` escapes clipping,
   *  but not stacking contexts: the panel still paints inside every one its
   *  ancestors creates — the now-playing bar's `isolation: isolate`, the
   *  full-screen player's `z-index: 20`, the shell's when the cover art
   *  reaches the window edge. Measured against those, an in-tree panel loses
   *  to layers in the root context: the footer shuffle popup used to sit
   *  *behind* an open library drill-down (`.over`, z-index 5), hidden by the
   *  very page it was meant to float over. Mounting the panel on `<body>`
   *  with `--z-popup` makes it compete in the root context, above the
   *  player overlay, every library and settings page, and the dev bench.
   *
   *  **Why there is no scrim.** A full-window scrim would cover the trigger
   *  as well as the page, and the trigger has to stay clickable to toggle
   *  the menu shut. Dismissal is a capture-phase `pointerdown` listener
   *  instead (see below): inside the panel or the trigger it does nothing,
   *  anywhere else it closes the menu and keeps that press from activating
   *  whatever was under the pointer — the "first click only dismisses"
   *  behaviour a scrim gave, without covering the button that opened it.
   *
   *  `settings/Select.svelte` is a native `<select>` on purpose and is not this:
   *  the OS popup it renders cannot be hung off an icon button, and these are
   *  three short fixed choices rather than a long system-supplied list. */

  import { tick } from 'svelte';
  import Icon from './icons/Icon.svelte';
  import { captureOrigin } from './shared-art';

  interface Props {
    /** The trigger, measured to place the panel. */
    anchor: HTMLElement | null;
    items: MenuItem<T>[];
    /** The item currently in effect; rendered checked. */
    value: T;
    onChoose: (value: T) => void;
    onClose: () => void;
    /** Names the menu for assistive technology. */
    label: string;
  }

  let { anchor, items, value, onChoose, onClose, label }: Props = $props();

  /** Gap between the trigger and the panel, and the margin kept from the
   *  window edge when the panel would otherwise run off it. */
  const GAP = 8;
  const EDGE = 8;

  let panel = $state<HTMLElement | undefined>(undefined);
  let left = $state(0);
  let top = $state(0);
  /** Hidden until measured: a panel painted at 0,0 for one frame reads as a
   *  flash in the corner of the window. */
  let placed = $state(false);

  /** Place the panel against the trigger, preferring above.
   *
   *  Above by default because both callers sit low in the window — the
   *  now-playing bar is the last thing before the bottom edge — and a menu
   *  opening downward from there would have nowhere to go. */
  async function place() {
    const rect = captureOrigin(anchor);
    if (!rect || !panel) return;
    await tick();

    const { offsetWidth: w, offsetHeight: h } = panel;
    const above = rect.y - GAP - h;
    const below = rect.y + rect.height + GAP;

    top = above >= EDGE ? above : Math.min(below, window.innerHeight - h - EDGE);
    // Centre on the trigger, then pull back inside the window.
    const centred = rect.x + rect.width / 2 - w / 2;
    left = Math.min(Math.max(centred, EDGE), Math.max(EDGE, window.innerWidth - w - EDGE));
    placed = true;
  }

  $effect(() => {
    void anchor;
    void items;
    void place();
  });

  /** Move the panel to `<body>` for as long as the menu is mounted, so its
   *  `--z-popup` competes in the root stacking context rather than inside
   *  the surface that opened it. See the header comment. */
  function portal(node: HTMLElement) {
    document.body.appendChild(node);
    return () => node.remove();
  }

  /** Outside-click dismissal, replacing the old full-window scrim.
   *
   *  A press inside the panel or on the trigger does nothing here — their
   *  own handlers run (choosing an item, or toggling the menu shut).
   *  Anywhere else, the menu closes *before* the page under the pointer
   *  reacts (`capture` phase plus `stopPropagation`), and the click that
   *  completes the press is swallowed, so dismissing the menu never also
   *  activates the thing that was clicked.
   *
   *  The swallow listener is registered on `window` and deliberately not
   *  removed by this effect's cleanup: closing unmounts the menu before
   *  the click arrives, and the click still has to be stopped. It is
   *  `once`, so it removes itself after firing; a press cancelled before
   *  its click removes it on `pointercancel` instead. */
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
      if (!(target instanceof Node)) return;
      if (panel?.contains(target) || anchor?.contains(target)) return;

      window.addEventListener('click', swallow, { capture: true, once: true });
      window.addEventListener('pointercancel', cancel, { capture: true, once: true });
      e.stopPropagation();
      onClose();
    }

    window.addEventListener('pointerdown', onPointerDown, true);
    return () => window.removeEventListener('pointerdown', onPointerDown, true);
  });

  /** Focus the checked item on open, so the keyboard starts where the
   *  current mode is rather than at the top of the list. */
  $effect(() => {
    if (!placed || !panel) return;
    const current = panel.querySelector<HTMLElement>('[aria-checked="true"]');
    (current ?? panel.querySelector<HTMLElement>('[role="menuitemradio"]'))?.focus();
  });

  function move(from: number, delta: number) {
    if (!panel) return;
    const buttons = [...panel.querySelectorAll<HTMLElement>('[role="menuitemradio"]')];
    const next = buttons[(from + delta + buttons.length) % buttons.length];
    next?.focus();
  }

  function onKeyDown(e: KeyboardEvent, index: number) {
    if (e.key === 'ArrowDown') {
      e.preventDefault();
      move(index, 1);
    } else if (e.key === 'ArrowUp') {
      e.preventDefault();
      move(index, -1);
    } else if (e.key === 'Escape') {
      e.preventDefault();
      // Focus goes back to the trigger: closing a menu with the keyboard and
      // landing on `<body>` loses the user's place entirely.
      anchor?.focus();
      onClose();
    } else if (e.key === 'Tab') {
      // Tabbing out of a popup closes it, rather than leaving a panel floating
      // over a screen the focus has already left.
      onClose();
    }
  }
</script>

<svelte:window
  onresize={() => void place()}
  onkeydown={(e) => {
    if (e.key === 'Escape') onClose();
  }}
/>

<div
  bind:this={panel}
  {@attach portal}
  class="menu"
  class:placed
  role="menu"
  aria-label={label}
  style:left="{left}px"
  style:top="{top}px"
>
  {#each items as item, i (item.value)}
    <button
      class="item"
      role="menuitemradio"
      aria-checked={item.value === value}
      onclick={() => onChoose(item.value)}
      onkeydown={(e) => onKeyDown(e, i)}
    >
      <span class="tick" aria-hidden="true">
        {#if item.value === value}<Icon name="check" size={14} />{/if}
      </span>
      <span class="label">{item.label}</span>
    </button>
  {/each}
</div>

<style>
  .menu {
    position: fixed;
    /* The top rung of the app's one stacking scale: above the player
       overlay (20), every library page and the dev bench panel (90).
       Only meaningful because the panel is portalled to `<body>` — in
       tree it would still be confined by its ancestors' contexts. */
    z-index: var(--z-popup);
    min-width: 184px;
    padding: 5px;
    display: flex;
    flex-direction: column;
    gap: 1px;
    border: 1px solid var(--border);
    border-radius: var(--r-md);
    background: var(--bg-surface);
    box-shadow: var(--shadow-2);
    /* Hidden rather than absent until placed: it has to be in the layout to
       be measured. */
    opacity: 0;
    /* Transform and opacity only — anything else drops frames in WebView2.
       The duration is a token, so reduced motion collapses it to 1ms. */
    transition:
      opacity var(--t-fast) var(--ease-out),
      transform var(--t-fast) var(--ease-out);
    transform: scale(0.96);
    transform-origin: center bottom;
  }

  .menu.placed {
    opacity: 1;
    transform: none;
  }

  .item {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 0 10px 0 6px;
    height: max(32px, var(--hit-min));
    border-radius: var(--r-sm);
    background: transparent;
    color: var(--text-muted);
    font: inherit;
    font-size: 12.5px;
    text-align: left;
    white-space: nowrap;
    cursor: pointer;
    transition:
      background var(--t-fast) var(--ease-out),
      color var(--t-fast) var(--ease-out);
  }

  .item:hover,
  .item:focus-visible {
    background: var(--bg-hover);
    color: var(--text);
  }

  .item[aria-checked='true'] {
    color: var(--text);
  }

  .tick {
    display: grid;
    place-items: center;
    width: 18px;
    flex: none;
    color: var(--accent);
  }

  .label {
    min-width: 0;
  }
</style>
