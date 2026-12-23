/** Whether the window is being used with a finger or with a mouse.
 *
 *  Written onto `<html>` as `data-input`, beside the appearance axes, so each
 *  skin can give its own finger-sized numbers — see docs/ui-skins.md. It is not
 *  an axis of its own: nobody chooses it, it follows the hand.
 *
 *  The last thing used rather than what the machine has. A laptop with a touch
 *  screen is a mouse machine until someone touches it, and big rows on every
 *  such laptop would be the wrong trade. A pen counts as a mouse: it hovers and
 *  it is as precise as one. */

export type InputMode = 'mouse' | 'touch';

/** How long a finger rests before it means the menu. */
const HOLD_MS = 500;
/** How far it may drift while it does, in pixels. Past this it is a scroll. */
const HOLD_SLOP = 10;
/** How long after a press the window changes size for it. Past the click, and
 *  past the second tap of a double tap, which must land on the same row. */
const SETTLE_MS = 350;

class InputState {
  mode = $state<InputMode>('mouse');

  /** The press under way has opened a menu, so what follows it — the click as
   *  the finger lifts — is not a tap. Cleared by the next press. */
  #menuOpened = false;
  /** The kind of pointer that last went down, for the events that do not say. */
  #lastPointer = '';

  #set(mode: InputMode) {
    if (mode === this.mode) return;
    // The attribute first: what wakes on `mode` reads row heights back out of
    // the stylesheet, and must find the new ones there.
    document.documentElement.dataset.input = mode;
    if (mode === 'mouse') delete document.documentElement.dataset.touched;
    this.mode = mode;
  }

  /** Follow the pointer. Called once per document, from its shell. */
  watch(): () => void {
    document.documentElement.dataset.input = this.mode;
    // A tablet with no mouse says so before it is touched.
    if (window.matchMedia('(pointer: coarse)').matches) this.#set('touch');

    let timer: ReturnType<typeof setTimeout> | undefined;
    // Never during the press: everything changes size, and a click is given to
    // whatever is under the finger when it lifts.
    const later = (mode: InputMode) => {
      clearTimeout(timer);
      if (mode !== this.mode) timer = setTimeout(() => this.#set(mode), SETTLE_MS);
    };

    // Long press, by hand. WebView2 may answer one with `contextmenu` as the
    // finger lifts or with nothing but a click, so the menu is asked for here,
    // through the same event a right click raises.
    let hold: ReturnType<typeof setTimeout> | undefined;
    let from = { x: 0, y: 0 };
    const letGo = () => clearTimeout(hold);

    const onPointerDown = (e: PointerEvent) => {
      this.#lastPointer = e.pointerType;
      clearTimeout(timer);
      letGo();
      // A second finger is a pinch, and says nothing about the first press.
      if (!e.isPrimary) return;
      this.#menuOpened = false;
      if (e.pointerType !== 'touch') return;
      // At once, unlike the mode. A tap hovers what it lands on before it
      // clicks, so anything drawn on hover would be uncovered and pressed by
      // the same tap; those rules ask for this to be absent.
      document.documentElement.dataset.touched = '';
      from = { x: e.clientX, y: e.clientY };
      hold = setTimeout(() => {
        e.target?.dispatchEvent(
          new PointerEvent('contextmenu', {
            bubbles: true,
            cancelable: true,
            composed: true,
            button: 2,
            clientX: from.x,
            clientY: from.y,
            pointerId: e.pointerId,
            pointerType: 'touch'
          })
        );
      }, HOLD_MS);
    };
    const onPointerMove = (e: PointerEvent) => {
      if (e.pointerType !== 'touch') return;
      if (Math.hypot(e.clientX - from.x, e.clientY - from.y) > HOLD_SLOP) letGo();
    };
    // The rest of a press that opened a menu: the click, and the webview's own
    // `contextmenu` if it sends one after all.
    const swallow = (e: MouseEvent) => {
      if (!this.#menuOpened || !e.isTrusted || !this.isTouch(e)) return;
      e.preventDefault();
      e.stopImmediatePropagation();
    };
    // Not `pointerup`: a finger that scrolls has its pointer cancelled as the
    // scroll starts, and rows must not change height in the middle of one.
    const onTouchEnd = (e: TouchEvent) => {
      if (e.touches.length === 0) later('touch');
    };
    const onPointerUp = (e: PointerEvent) => {
      letGo();
      if (e.pointerType === 'mouse') later('mouse');
    };

    const gone = new AbortController();
    const seen = { capture: true, passive: true, signal: gone.signal };
    window.addEventListener('pointerdown', onPointerDown, seen);
    window.addEventListener('pointermove', onPointerMove, seen);
    window.addEventListener('pointerup', onPointerUp, seen);
    window.addEventListener('pointercancel', letGo, seen);
    window.addEventListener('touchend', onTouchEnd, seen);
    window.addEventListener('touchcancel', onTouchEnd, seen);
    window.addEventListener('click', swallow, { capture: true, signal: gone.signal });
    window.addEventListener('contextmenu', swallow, { capture: true, signal: gone.signal });
    return () => {
      clearTimeout(timer);
      letGo();
      gone.abort();
    };
  }

  /** Whether an event came from a finger. `click` and `contextmenu` carry the
   *  pointer they came from; `dblclick` does not, and is asked of the press. */
  isTouch(event: MouseEvent): boolean {
    const type = event instanceof PointerEvent ? event.pointerType : '';
    return (type || this.#lastPointer) === 'touch';
  }

  /** Say that this event opened a menu. A handler that answers a long press
   *  must, or the finger lifting also presses what the menu was opened on. */
  menuOpened(event: MouseEvent) {
    if (event.type === 'contextmenu' && this.isTouch(event)) this.#menuOpened = true;
  }

  /** Whether a click is a finger's tap, and not the second half of a double
   *  tap. That is a finger's as well, so ask {@link isTouch} before treating a
   *  "no" as a mouse. */
  isTap(event: MouseEvent): boolean {
    return this.isTouch(event) && event.detail <= 1;
  }
}

export const input = new InputState();
