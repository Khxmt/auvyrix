import type { ArtOrigin } from '../shared-art';

export type ViewId =
  | 'folders'
  | 'albums'
  | 'artists'
  | 'genres'
  | 'playlists'
  | 'queue'
  | 'radio'
  | 'podcasts'
  | 'servers'
  | 'settings';

class UiState {
  /** Active library view in the main content area. */
  view = $state<ViewId>('albums');
  /** Full-screen player overlay. */
  playerOpen = $state(false);
  /** Narrow nav rail (icons only). */
  railCollapsed = $state(false);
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

  go(view: ViewId) {
    this.view = view;
    this.query = '';
  }

  /** Open the player, optionally growing its artwork out of the tile or row
   *  the user clicked. */
  openPlayer(origin: ArtOrigin | null = null) {
    this.playerArtOrigin = origin;
    this.playerOpen = true;
  }

  closePlayer() {
    this.playerOpen = false;
    this.playerArtOrigin = null;
  }

  togglePlayer() {
    if (this.playerOpen) this.closePlayer();
    else this.openPlayer();
  }
}

export const ui = new UiState();
