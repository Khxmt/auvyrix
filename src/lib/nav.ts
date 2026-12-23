/** The pages of the nav rail, in rail order.
 *
 *  Here rather than in `NavRail.svelte` because the hotkeys number the same
 *  pages: Ctrl+3 has to be the third one down, and a second list would be free
 *  to disagree about which that is. */

import type { MessageKey } from './i18n/index.svelte';
import type { IconName } from './icons/paths';
import { downloads } from './stores/downloads.svelte';
import { settings } from './stores/settings.svelte';
import type { ViewId } from './stores/ui.svelte';

export interface NavItem {
  id: ViewId;
  label: MessageKey;
  icon: IconName;
}

export const libraryNav: NavItem[] = [
  { id: 'songs', label: 'nav.songs', icon: 'track' },
  { id: 'albums', label: 'nav.albums', icon: 'album' },
  { id: 'artists', label: 'nav.artists', icon: 'artist' },
  { id: 'genres', label: 'nav.genres', icon: 'genre' },
  { id: 'folders', label: 'nav.folders', icon: 'folder' },
  { id: 'playlists', label: 'nav.playlists', icon: 'playlist' },
  { id: 'queue', label: 'nav.queue', icon: 'queue' }
];

export const streamingNav: NavItem[] = [
  { id: 'discover', label: 'nav.discover', icon: 'discover' },
  { id: 'downloads', label: 'nav.downloads', icon: 'download' },
  { id: 'radio', label: 'nav.radio', icon: 'radio' },
  { id: 'podcasts', label: 'nav.podcasts', icon: 'podcast' },
  { id: 'servers', label: 'nav.servers', icon: 'server' }
];

/** Whether a page is one of the library's, which is what has a background. */
export function isLibraryView(id: ViewId): boolean {
  return libraryNav.some((item) => item.id === id);
}

/** Whether the rail is showing a page.
 *
 *  The streaming ones are the user's choice (Settings → Streaming). Discover
 *  works and is shown by default. Downloads goes with it, and stays for as long
 *  as something is in its list. The other three are placeholders, hidden until
 *  asked for.
 *
 *  Reads reactive state, so a caller inside `$derived` follows it. */
export function navVisible(id: ViewId): boolean {
  switch (id) {
    case 'discover':
      return settings.streamingShowDiscover;
    case 'downloads':
      return settings.streamingShowDiscover || downloads.list.length > 0;
    case 'radio':
      return settings.streamingShowRadio;
    case 'podcasts':
      return settings.streamingShowPodcasts;
    case 'servers':
      return settings.streamingShowServers;
    default:
      return true;
  }
}
