/** Floating, app-wide action feedback.
 *
 *  One store for every transient confirmation and failure the user should see
 *  wherever they are in the app — including with the full-screen player up or
 *  over a settings page. A toast is deliberately short-lived and carries no
 *  state the views depend on: a failed save still leaves the form ready to
 *  retry, and a successful one still updates the list it belongs to.
 *
 *  The store owns the timers so dismissing, hovering or blowing past the stack
 *  cap cannot leave a callback firing into a removed toast. Pausing on hover
 *  and focus gives the pointer or keyboard time to read a long path or error
 *  without pinning the stack open once attention moves on. */

export type ToastTone = 'success' | 'info' | 'warning' | 'error';

export interface ToastItem {
  id: number;
  message: string;
  tone: ToastTone;
}

export interface ToastOptions {
  /** Defaults to `info`. */
  tone?: ToastTone;
  /** Milliseconds on screen; `0` keeps the toast until dismissed. */
  duration?: number;
}

export type ToastMethodOptions = Omit<ToastOptions, 'tone'>;

/** Long enough to read, short enough that a stack never becomes a log. */
const DURATIONS: Record<ToastTone, number> = {
  success: 3200,
  info: 3600,
  warning: 4800,
  error: 6200
};

/** How many toasts may sit on screen together. The oldest makes room. */
const MAX_VISIBLE = 4;

interface TimerEntry {
  handle: ReturnType<typeof setTimeout>;
  startedAt: number;
}

class ToastStore {
  items = $state<ToastItem[]>([]);

  private nextId = 1;
  private timers = new Map<number, TimerEntry>();
  private remaining = new Map<number, number>();

  /** Show a toast. Returns its id, or `0` when the message is blank. */
  notify(message: string, options: ToastOptions = {}): number {
    const text = message.trim();
    if (text === '') return 0;
    const tone = options.tone ?? 'info';
    const duration = Math.max(0, options.duration ?? DURATIONS[tone]);
    const id = this.nextId++;

    const next = [...this.items, { id, message: text, tone }];
    while (next.length > MAX_VISIBLE) {
      const dropped = next.shift();
      if (dropped) this.forget(dropped.id);
    }
    this.items = next;

    if (duration > 0) {
      this.remaining.set(id, duration);
      this.schedule(id);
    }
    return id;
  }

  success(message: string, options: ToastMethodOptions = {}): number {
    return this.notify(message, { ...options, tone: 'success' });
  }

  info(message: string, options: ToastMethodOptions = {}): number {
    return this.notify(message, { ...options, tone: 'info' });
  }

  warning(message: string, options: ToastMethodOptions = {}): number {
    return this.notify(message, { ...options, tone: 'warning' });
  }

  error(message: string, options: ToastMethodOptions = {}): number {
    return this.notify(message, { ...options, tone: 'error' });
  }

  /** Remove one toast now, clearing its timer. */
  dismiss(id: number) {
    this.forget(id);
    this.items = this.items.filter((item) => item.id !== id);
  }

  /** Remove every toast (used when the UI is going away). */
  dismissAll() {
    for (const id of [...this.timers.keys()]) this.forget(id);
    this.remaining.clear();
    this.items = [];
  }

  /** Freeze one toast's countdown — pointer over it, or focus inside it. */
  pause(id: number) {
    const entry = this.timers.get(id);
    if (!entry) return;
    clearTimeout(entry.handle);
    this.timers.delete(id);
    const left = Math.max(0, (this.remaining.get(id) ?? 0) - (Date.now() - entry.startedAt));
    this.remaining.set(id, left);
  }

  /** Continue a paused countdown from where it stopped. */
  resume(id: number) {
    if (this.timers.has(id)) return;
    if (!this.items.some((item) => item.id === id)) return;
    const left = this.remaining.get(id) ?? 0;
    if (left <= 0) {
      this.dismiss(id);
      return;
    }
    this.schedule(id);
  }

  private schedule(id: number) {
    const left = this.remaining.get(id) ?? 0;
    if (left <= 0) {
      this.dismiss(id);
      return;
    }
    const handle = setTimeout(() => {
      this.timers.delete(id);
      this.remaining.delete(id);
      this.items = this.items.filter((item) => item.id !== id);
    }, left);
    this.timers.set(id, { handle, startedAt: Date.now() });
  }

  private forget(id: number) {
    const entry = this.timers.get(id);
    if (entry) {
      clearTimeout(entry.handle);
      this.timers.delete(id);
    }
    this.remaining.delete(id);
  }
}

export const toast = new ToastStore();
