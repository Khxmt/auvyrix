import type { ArtOrigin } from '../shared-art';
import { library } from './library.svelte';

export type ViewId =
  | 'songs'
  | 'folders'
  | 'albums'
  | 'artists'
  | 'genres'
  | 'playlists'
  | 'queue'
  | 'discover'
  | 'downloads'
  | 'radio'
  | 'podcasts'
  | 'servers'
  | 'settings';

/** A Settings sub-page. Settings is a root list of categories that drill into
 *  one of these; null is the list itself. */
export type SettingsPageId =
  | 'general'
  | 'look'
  | 'visualizer'
  | 'lyrics'
  | 'audio'
  | 'library'
  | 'streaming'
  | 'dsp'
  | 'credits';

/** Below this window width the open rail leaves the content less room than its
 *  own controls need. The same step the now-playing bar and the player's
 *  header change layout at. */
const NARROW_QUERY = '(width < 620px)';

class UiState {
  /** Active library view in the main content area. */
  view = $state<ViewId>('songs');

  /** Open Settings sub-page, or null for the root list.
   *
   *  Here rather than in a local `$state` inside the view because clicking
   *  Settings in the rail while already inside a sub-page must return to the
   *  root, and the rail talks to `go`, not to the view. */
  settingsPage = $state<SettingsPageId | null>(null);
  /** Full-screen player overlay. */
  playerOpen = $state(false);
  /** The player is closing: still mounted, playing its fade-and-drop exit
   *  until `finishClose` unmounts it. Split from `playerOpen` so the exit
   *  has somewhere to live — unmounting on close made any exit animation
   *  impossible, because the element was gone in the same tick. */
  playerExiting = $state(false);
  /** The user's own choice of a narrow nav rail (icons only). */
  railCollapsed = $state(false);
  /** The window is too narrow for an open rail. Kept apart from
   *  `railCollapsed` so widening the window restores what the user chose. */
  windowNarrow = $state(false);
  /** Whether the rail is drawn as icons only, for either reason. */
  readonly railCompact = $derived(this.railCollapsed || this.windowNarrow);
  /** The loading screen has gone, or is on its way out. See `lib/boot.ts`. */
  booted = $state(false);
  /** The keyboard shortcuts dialog. */
  hotkeysOpen = $state(false);
  /** A hotkey asked for the search box. The shell focuses it, once nothing is
   *  covering it, and clears this. */
  searchWanted = $state(false);
  /** Live search query for the active view. */
  query = $state('');

  /** Where a cover was when it was clicked, so the bigger one it opens can
   *  grow out of it.
   *
   *  Two fields rather than one because the two surfaces nest: a tile opens
   *  the detail screen, and the detail's own cover opens the player. Sharing
   *  one field would leave the player growing out of the tile the detail was
   *  opened from, which is somewhere it has not been for several screens.
   *
   *  Plain fields rather than `$state`: each is read once by a transition and
   *  nothing renders it, so writing one must not invalidate anything. */
  detailArtOrigin: ArtOrigin | null = null;
  playerArtOrigin: ArtOrigin | null = null;

  constructor() {
    if (typeof window === 'undefined' || !window.matchMedia) return;
    const mq = window.matchMedia(NARROW_QUERY);
    this.windowNarrow = mq.matches;
    mq.addEventListener('change', (e) => (this.windowNarrow = e.matches));
  }

  go(view: ViewId) {
    // Navigating dismisses the player. The rail lives outside `<main>`, so it
    // stays clickable while the player covers the content area; without this
    // the destination would mount behind the overlay — inert and invisible —
    // and the player would appear to sit on top of it (Settings in
    // particular: there is no way from there back except the player's own
    // close control). `closePlayer` only starts the exit; the shell keeps
    // the player mounted for the fade, over the view just navigated to.
    this.closePlayer();
    // A drill-down belongs to the screen it was opened from, and is closed
    // here — in the navigation itself — rather than from an effect that reads
    // `view` after the fact. The ordering matters: an effect runs *after* the
    // destination has rendered, so the new screen mounted its own copy of the
    // detail over an album that was still open, and nulling the selection a
    // tick later re-ran that fresh component's deriveds on a null selection.
    // The error that threw abandoned the flush with the detail still painted
    // over the screen just navigated to — Albums, into an album, then Songs
    // showed the album, not the songs. Closing first means the destination
    // never renders a drill-down to begin with.
    library.closeSelection();
    this.view = view;
    this.query = '';
    // Settings always opens on its root list, including when it is already the
    // active view: the rail entry is the way back out of a sub-page.
    this.settingsPage = null;
  }

  /** Drill into a Settings category. */
  openSettingsPage(page: SettingsPageId) {
    this.settingsPage = page;
  }

  /** Back to the Settings root list. */
  closeSettingsPage() {
    this.settingsPage = null;
  }

  /** Open the player, optionally growing its artwork out of the tile or row
   *  the user clicked. */
  openPlayer(origin: ArtOrigin | null = null) {
    this.playerArtOrigin = origin;
    // Reopening mid-exit cancels the exit: the shell's timer effect cleans
    // up after `playerExiting` going false, and the fade reverses.
    this.playerExiting = false;
    this.playerOpen = true;
  }

  /** Begin closing. The shell keeps the player mounted for the exit
   *  animation's duration, then calls `finishClose`. */
  closePlayer() {
    if (!this.playerOpen || this.playerExiting) return;
    this.playerExiting = true;
  }

  /** End the exit: unmount. */
  finishClose() {
    this.playerOpen = false;
    this.playerExiting = false;
    this.playerArtOrigin = null;
  }

  togglePlayer() {
    if (this.playerOpen) this.closePlayer();
    else this.openPlayer();
  }
}

export const ui = new UiState();
