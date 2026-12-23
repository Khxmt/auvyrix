/** Arrow keys inside a list or a grid.
 *
 *  Tab alone cannot get through a long list: it stops at every control of every
 *  row, and a virtualized one only has the rows near the viewport to stop at.
 *  So the arrows move between rows, and the list brings the destination into
 *  the DOM before it is focused.
 *
 *  A row is whatever carries `data-index`. The list itself is marked with
 *  `data-arrow-list`, which is how `hotkeys.ts` finds one to move into. */

import { tick } from 'svelte';

export interface ListKeys {
  /** Rows in the whole list, not only the ones in the DOM. */
  count: () => number;
  /** Items per row; 1 for a list. */
  columns?: () => number;
  /** Bring an item into view, rendering it if it is virtualized away. */
  reveal?: (index: number) => void;
}

const LIST = '[data-arrow-list]';
const CONTROLS = 'button, a[href], [tabindex="0"]';

/** Where the focus last was in each list, so coming back from an album lands on
 *  the tile that opened it rather than at the top of the screen. */
const lastIndex = new WeakMap<HTMLElement, number>();

function indexOf(row: HTMLElement): number {
  return Number(row.dataset.index);
}

/** A row's controls in order. The row is its own control when it is a button. */
function controlsOf(row: HTMLElement): HTMLElement[] {
  return row.matches(CONTROLS) ? [row] : [...row.querySelectorAll<HTMLElement>(CONTROLS)];
}

/** Focus the control at `slot`, so moving down from one row's Remove lands on
 *  the next row's Remove. The first one stands in where that is missing or
 *  disabled. */
function focusRow(row: HTMLElement, slot = 0): boolean {
  const controls = controlsOf(row);
  const wanted = controls[slot];
  const usable = wanted && !wanted.matches(':disabled') ? wanted : controls[0];
  // The list has already scrolled to it, by less than the browser would.
  usable?.focus({ preventScroll: true });
  return usable !== undefined;
}

/** Attachment giving an element the arrow keys. */
export function listKeys({ count, columns = () => 1, reveal }: ListKeys) {
  return (list: HTMLElement) => {
    list.setAttribute('data-arrow-list', '');

    function target(e: KeyboardEvent, row: HTMLElement): number | null {
      const index = indexOf(row);
      const last = count() - 1;
      const across = columns();
      const page = () => {
        const height = Math.min(list.clientHeight, window.innerHeight);
        return Math.max(1, Math.floor(height / Math.max(1, row.offsetHeight))) * across;
      };
      switch (e.key) {
        case 'ArrowUp':
          return index - across < 0 ? index : index - across;
        case 'ArrowDown':
          // Off a full row onto a short last one lands on its last item; from
          // the last row there is nowhere to go.
          return Math.floor(index / across) === Math.floor(last / across)
            ? index
            : Math.min(last, index + across);
        case 'PageUp':
          return Math.max(0, index - page());
        case 'PageDown':
          return Math.min(last, index + page());
        case 'Home':
          return 0;
        case 'End':
          return last;
        case 'ArrowLeft':
          return across > 1 ? Math.max(0, index - 1) : null;
        case 'ArrowRight':
          return across > 1 ? Math.min(last, index + 1) : null;
        default:
          return null;
      }
    }

    async function onKeyDown(e: KeyboardEvent) {
      if (e.ctrlKey || e.shiftKey || e.altKey || e.metaKey) return;
      const from = e.target as HTMLElement;
      if (from.closest('input, textarea, select, [role="slider"]')) return;
      const row = from.closest<HTMLElement>('[data-index]');
      if (!row) return;
      const next = target(e, row);
      if (next === null) return;
      // Also when there is nowhere to go, or the browser scrolls instead.
      e.preventDefault();
      if (next === indexOf(row)) return;

      const slot = Math.max(0, controlsOf(row).indexOf(from));
      reveal?.(next);
      await tick();
      const to = list.querySelector<HTMLElement>(`[data-index="${next}"]`);
      if (!to) return;
      if (!reveal) to.scrollIntoView({ block: 'nearest' });
      focusRow(to, slot);
    }

    function onFocusIn(e: FocusEvent) {
      const row = (e.target as HTMLElement).closest<HTMLElement>('[data-index]');
      if (row) lastIndex.set(list, indexOf(row));
    }

    list.addEventListener('keydown', onKeyDown);
    list.addEventListener('focusin', onFocusIn);
    return () => {
      list.removeEventListener('keydown', onKeyDown);
      list.removeEventListener('focusin', onFocusIn);
    };
  };
}

/** Move the focus into the list on screen. False when there is none.
 *
 *  `top` starts at the first row, for a list the user has just searched for.
 *  Otherwise it is the row they were last on, or the playing one, as long as
 *  that is on screen: this never scrolls the list out from under a reader. */
export function focusList(top = false): boolean {
  for (const list of document.querySelectorAll<HTMLElement>(LIST)) {
    if (list.closest('[inert]') || list.getClientRects().length === 0) continue;
    const box = list.getBoundingClientRect();
    const rows = [...list.querySelectorAll<HTMLElement>('[data-index]')].filter((row) => {
      const r = row.getBoundingClientRect();
      return r.top >= box.top - 1 && r.top < Math.min(box.bottom, window.innerHeight);
    });
    const row =
      (top
        ? undefined
        : (rows.find((r) => indexOf(r) === lastIndex.get(list)) ??
          rows.find((r) => r.matches('[aria-current]') || r.querySelector('[aria-current]')))) ??
      rows[0];
    if (row && focusRow(row)) return true;
  }
  return false;
}
