/** Every hotkey, for both windows.
 *
 *  One table that is both what the keys do and what the shortcuts dialog lists,
 *  so the dialog cannot promise a key that does nothing.
 *
 *  In-window only. The keys that work from another application are the hardware
 *  media keys, which Windows routes to the active player (`os/media.rs`); a
 *  registered global hotkey would take the combination from every other program.
 *
 *  Whoever has the focus comes first. A plain key is heard as it bubbles, after
 *  the focused control, and dropped if that control used it: arrows on the
 *  volume knob turn the knob. A Ctrl combination is heard on the way down,
 *  because the sliders take any arrow without looking at Ctrl, and Ctrl+→ has to
 *  mean Next even just after a click on the seek bar. */

import { t, type MessageKey } from './i18n/index.svelte';
import { tick } from 'svelte';
import { ipc, IpcUnavailableError } from './ipc';
import { focusList } from './list-keys';
import { libraryNav, navVisible, streamingNav } from './nav';
import { library } from './stores/library.svelte';
import { player, type RepeatMode } from './stores/player.svelte';
import { playlist, repeatLabel } from './stores/playlist.svelte';
import { settings } from './stores/settings.svelte';
import { toast } from './stores/toast.svelte';
import { ui } from './stores/ui.svelte';

export const HOTKEY_GROUPS = [
  'hotkeys.group.playback',
  'hotkeys.group.go',
  'hotkeys.group.lists',
  'hotkeys.group.player',
  'hotkeys.group.window'
] as const satisfies MessageKey[];

interface Combo {
  /** As `keyOf` names it: `KeyboardEvent.key`, lower case. */
  key: string;
  ctrl?: true;
  shift?: true;
  /** Still answers while a text field has the focus. */
  typing?: true;
  /** Still answers in a search field, which is a text field to everything else. */
  search?: true;
  /** Still answers with a dialog or a menu up. */
  modal?: true;
}

export interface Hotkey {
  group: (typeof HOTKEY_GROUPS)[number];
  label: MessageKey;
  /** Number the label leaves room for. */
  n?: number;
  /** Key caps for the dialog, one list per way of pressing it. */
  caps: string[][];
  /** Left out for a key that a component handles itself and is only listed. */
  on?: Combo[];
  /** Fires again while the key is held. */
  repeat?: true;
  when?: () => boolean;
  /** Return false when there was nothing to do, to leave the key to the page. */
  run?: () => boolean | void;
}

const SEEK_SECONDS = 5;
const VOLUME_PERCENT = 5;

function ignoreOutsideTauri(what: string) {
  return (e: unknown) => {
    if (!(e instanceof IpcUnavailableError)) console.error(`${what} failed`, e);
  };
}

function stepVolume(percent: number) {
  player.setVolume(Math.round(player.volume * 100 + percent) / 100);
}

/** The keys both windows answer. */
const transport: Hotkey[] = [
  {
    group: 'hotkeys.group.playback',
    label: 'hotkeys.playPause',
    caps: [['Space'], ['Ctrl', 'Space']],
    on: [{ key: ' ' }, { key: ' ', ctrl: true, typing: true, modal: true }],
    run: () => {
      if (player.hasTrack) player.toggle();
    }
  },
  {
    group: 'hotkeys.group.playback',
    label: 'hotkeys.next',
    caps: [['Ctrl', '→']],
    on: [{ key: 'arrowright', ctrl: true, modal: true }],
    run: () => {
      if (player.hasTrack) playlist.next();
    }
  },
  {
    group: 'hotkeys.group.playback',
    label: 'hotkeys.previous',
    caps: [['Ctrl', '←']],
    on: [{ key: 'arrowleft', ctrl: true, modal: true }],
    run: () => {
      if (player.hasTrack) playlist.previous();
    }
  },
  {
    group: 'hotkeys.group.playback',
    label: 'hotkeys.forward',
    n: SEEK_SECONDS,
    caps: [['Shift', '→']],
    on: [{ key: 'arrowright', shift: true }],
    repeat: true,
    run: () => player.nudge(SEEK_SECONDS)
  },
  {
    group: 'hotkeys.group.playback',
    label: 'hotkeys.back',
    n: SEEK_SECONDS,
    caps: [['Shift', '←']],
    on: [{ key: 'arrowleft', shift: true }],
    repeat: true,
    run: () => player.nudge(-SEEK_SECONDS)
  },
  {
    group: 'hotkeys.group.playback',
    label: 'hotkeys.volumeUp',
    caps: [['Ctrl', '↑']],
    on: [{ key: 'arrowup', ctrl: true, modal: true }],
    repeat: true,
    run: () => stepVolume(VOLUME_PERCENT)
  },
  {
    group: 'hotkeys.group.playback',
    label: 'hotkeys.volumeDown',
    caps: [['Ctrl', '↓']],
    on: [{ key: 'arrowdown', ctrl: true, modal: true }],
    repeat: true,
    run: () => stepVolume(-VOLUME_PERCENT)
  },
  {
    group: 'hotkeys.group.playback',
    label: 'player.mute',
    caps: [['M']],
    on: [{ key: 'm' }],
    run: () => {
      player.toggleMute();
      toast.info(player.muted ? t('player.muted') : t('player.volumeAt', { volume: Math.round(player.volume * 100) }));
    }
  }
];

const quit: Hotkey = {
  group: 'hotkeys.group.window',
  // For real, past a close button that may be set to hide to the tray.
  label: 'hotkeys.quit',
  caps: [['Ctrl', 'Q']],
  on: [{ key: 'q', ctrl: true, typing: true, modal: true }],
  run: () => {
    ipc.quit().catch(ignoreOutsideTauri('window_quit'));
  }
};

/** Shuffle and repeat step on from what the queue says now, and the queue is in
 *  Rust: a second press has to wait for the answer to the first, or both read
 *  the same mode and one of them is lost. */
let modeChange = Promise.resolve();

function changeMode(step: () => Promise<void>) {
  modeChange = modeChange.then(step);
}

const NEXT_REPEAT: Record<RepeatMode, RepeatMode> = { off: 'all', all: 'one', one: 'off' };

export const mainHotkeys: Hotkey[] = [
  ...transport,
  // Not in the mini player's table: its window does not mirror the queue, so it
  // could not say which way either of these was about to go.
  {
    group: 'hotkeys.group.playback',
    label: 'hotkeys.shuffle',
    caps: [['S']],
    on: [{ key: 's' }],
    run: () =>
      changeMode(() => {
        const on = !playlist.shuffle;
        toast.info(on ? t('shuffle.songs') : t('shuffle.off'));
        return playlist.setShuffle(on);
      })
  },
  {
    group: 'hotkeys.group.playback',
    label: 'hotkeys.repeat',
    caps: [['R']],
    on: [{ key: 'r' }],
    run: () =>
      changeMode(() => {
        const mode = NEXT_REPEAT[playlist.repeat];
        toast.info(repeatLabel(mode));
        return playlist.setRepeat(mode);
      })
  },

  // The rail's order, so the number is the position on screen. The nine digits
  // run out at Downloads; the pages after it are placeholders.
  ...[...libraryNav, ...streamingNav].slice(0, 9).map(
    (item, i): Hotkey => ({
      group: 'hotkeys.group.go',
      label: item.label,
      caps: [['Ctrl', String(i + 1)]],
      on: [{ key: String(i + 1), ctrl: true, typing: true }],
      when: () => navVisible(item.id),
      run: () => ui.go(item.id)
    })
  ),
  {
    group: 'hotkeys.group.go',
    label: 'nav.settings',
    caps: [['Ctrl', ',']],
    on: [{ key: ',', ctrl: true, typing: true }],
    run: () => ui.go('settings')
  },
  {
    group: 'hotkeys.group.go',
    label: 'common.search',
    caps: [['Ctrl', 'F'], ['/']],
    on: [{ key: 'f', ctrl: true, typing: true }, { key: '/' }],
    run: () => {
      // Both cover the search box. The shell focuses it once they are gone.
      ui.closePlayer();
      library.closeSelection();
      ui.searchWanted = true;
    }
  },
  {
    group: 'hotkeys.group.go',
    label: 'hotkeys.player',
    caps: [['P']],
    on: [{ key: 'p' }],
    run: () => {
      if (ui.playerOpen || player.hasTrack) ui.togglePlayer();
    }
  },

  {
    group: 'hotkeys.group.lists',
    label: 'hotkeys.intoList',
    caps: [['↓'], ['↑']],
    on: [{ key: 'arrowdown', search: true }, { key: 'arrowup' }],
    run: () => focusList(searchField(document.activeElement) !== null)
  },
  {
    group: 'hotkeys.group.lists',
    label: 'hotkeys.screenful',
    caps: [['PgUp'], ['PgDn'], ['Home'], ['End']]
  },
  { group: 'hotkeys.group.lists', label: 'hotkeys.playRow', caps: [['Enter']] },
  { group: 'hotkeys.group.lists', label: 'hotkeys.rowButtons', caps: [['Tab']] },
  {
    group: 'hotkeys.group.lists',
    label: 'hotkeys.clearSearch',
    caps: [['Esc']],
    on: [{ key: 'escape', search: true }],
    run: () => {
      const field = searchField(document.activeElement);
      if (!field) return false;
      if (field.value === '') {
        field.blur();
        return;
      }
      field.value = '';
      field.dispatchEvent(new Event('input', { bubbles: true }));
    }
  },
  { group: 'hotkeys.group.lists', label: 'hotkeys.backOut', caps: [['Esc']] },

  { group: 'hotkeys.group.player', label: 'hotkeys.sideways', caps: [['←'], ['→']] },
  { group: 'hotkeys.group.player', label: 'nav.lyrics', caps: [['L']] },
  {
    group: 'hotkeys.group.player',
    label: 'hotkeys.queuePane',
    caps: [['Q']],
    when: () => settings.playerQueuePane
  },
  { group: 'hotkeys.group.player', label: 'common.close', caps: [['Esc']] },

  {
    group: 'hotkeys.group.window',
    label: 'hotkeys.mini',
    caps: [['Ctrl', 'M']],
    on: [{ key: 'm', ctrl: true, typing: true }],
    run: () => {
      ipc.enterMini(settings.miniMode).catch(ignoreOutsideTauri('window_enter_mini'));
    }
  },
  {
    group: 'hotkeys.group.window',
    label: 'hotkeys.thisList',
    caps: [['?'], ['F1']],
    on: [{ key: '?' }, { key: 'f1', typing: true }],
    run: () => {
      ui.hotkeysOpen = true;
    }
  },
  quit
];

export const miniHotkeys: Hotkey[] = [
  ...transport,
  {
    group: 'hotkeys.group.window',
    label: 'hotkeys.fullWindow',
    caps: [['Ctrl', 'M']],
    on: [{ key: 'm', ctrl: true }],
    run: () => {
      ipc.exitMini().catch(ignoreOutsideTauri('window_exit_mini'));
    }
  },
  quit
];

/** A search box, which the arrow keys may leave and Escape clears. */
function searchField(el: Element | null): HTMLInputElement | null {
  return el instanceof HTMLInputElement && el.matches('[data-search]') ? el : null;
}

/** Put the caret in the search box of the screen that is up, or in the one on
 *  Songs when this screen has none. */
export async function focusSearch() {
  const find = () =>
    [...document.querySelectorAll<HTMLInputElement>('input[data-search]')].find(
      (el) => !el.closest('[inert]') && el.getClientRects().length > 0
    );
  let field = find();
  if (!field) {
    ui.go('songs');
    await tick();
    field = find();
  }
  field?.focus();
  field?.select();
}

/** Name a key by what is printed on it, falling back to where it is.
 *
 *  Digits go by position, because on a French keyboard Ctrl+1 types `&`. Letters
 *  go by what they type, so that M is the key marked M on any Latin layout; one
 *  that types no Latin letters at all has only the position to go on. */
function keyOf(e: KeyboardEvent): string {
  const digit = /^Digit([1-9])$/.exec(e.code)?.[1];
  if (digit && e.ctrlKey) return digit;
  if (e.key.length === 1 && e.key > '\u024f') {
    const letter = /^Key([A-Z])$/.exec(e.code)?.[1];
    if (letter) return letter.toLowerCase();
    if (e.code === 'Slash') return e.shiftKey ? '?' : '/';
    if (e.code === 'Comma') return ',';
  }
  return e.key.toLowerCase();
}

function matches(combo: Combo, e: KeyboardEvent, key: string): boolean {
  if (combo.key !== key || (combo.ctrl ?? false) !== e.ctrlKey) return false;
  // Which of these needs Shift depends on the layout, and the character already
  // says that whatever it took was pressed.
  if (key === '/' || key === '?') return true;
  return (combo.shift ?? false) === e.shiftKey;
}

function isTyping(target: Element | null): boolean {
  const field = target?.closest('input, textarea, select, [contenteditable]');
  return !!field && !field.matches('input:is([type="checkbox"], [type="radio"], [type="range"])');
}

/** Whether Space belongs to the control that has the focus.
 *
 *  A button reached with Tab keeps it, or it could not be pressed. One that was
 *  clicked does not: the focus stays behind on it, and Space after a click on
 *  Next would skip another track instead of pausing. Nor does anything in a
 *  list, where Enter does the pressing and Space pauses from any row. */
function ownsSpace(target: Element | null, clicked: boolean): boolean {
  if (!target) return false;
  if (target.closest('input, [role="switch"], [role="checkbox"], [role="radio"]')) return true;
  if (target.closest('[data-arrow-list]')) return false;
  return !clicked && target.closest('button, a[href], summary, [role="button"]') !== null;
}

/** Something is up that the keys must not reach past. The full-screen player is
 *  a dialog too, but one they are for: it says so with `data-hotkeys`. */
function covered(): boolean {
  return document.querySelector('[aria-modal="true"]:not([data-hotkeys]), [role="menu"]') !== null;
}

/** Listen for a table's keys on this window. Returns the way to stop. */
export function bindHotkeys(table: Hotkey[]): () => void {
  /** The focus was last moved by the pointer rather than by a key. */
  let clicked = false;

  function handle(e: KeyboardEvent) {
    // Alt is the menu key, and Ctrl+Alt is AltGr: it types characters.
    if (e.defaultPrevented || e.isComposing || e.altKey || e.metaKey) return;
    const key = keyOf(e);
    const target = e.target instanceof Element ? e.target : null;

    for (const hotkey of table) {
      const combo = hotkey.on?.find((c) => matches(c, e, key));
      if (!combo || hotkey.when?.() === false) continue;
      if (!combo.modal && covered()) return;
      if (!combo.typing && isTyping(target) && !(combo.search && searchField(target))) return;
      if (key === ' ' && !combo.ctrl && ownsSpace(target, clicked)) return;
      // A held key is still this hotkey's, even when it only fires once.
      if ((!e.repeat || hotkey.repeat) && hotkey.run?.() === false) return;
      e.preventDefault();
      e.stopPropagation();
      return;
    }
  }

  const onDown = (e: KeyboardEvent) => {
    if (e.key === 'Tab' || e.key.startsWith('Arrow')) clicked = false;
    if (e.ctrlKey) handle(e);
  };
  const onBubble = (e: KeyboardEvent) => {
    if (!e.ctrlKey) handle(e);
  };
  const onPointer = () => (clicked = true);

  window.addEventListener('keydown', onDown, { capture: true });
  window.addEventListener('keydown', onBubble);
  window.addEventListener('pointerdown', onPointer, { capture: true });
  return () => {
    window.removeEventListener('keydown', onDown, { capture: true });
    window.removeEventListener('keydown', onBubble);
    window.removeEventListener('pointerdown', onPointer, { capture: true });
  };
}
