/** What is being saved, as the webview mirrors it.
 *
 *  Rust owns the list and does the work. This holds a copy to draw, and asks
 *  for the list again when an event says that it changed. How far a file has
 *  got comes with the event itself, so a busy page asks for nothing. */

import { t, tn } from '../i18n/index.svelte';
import { ipc, IpcUnavailableError } from '../ipc';
import type { ConvertId, Download, DownloadsState } from '../ipc';
import { toast } from './toast.svelte';

const IDLE: DownloadsState = { revision: -1, moving: [], unfinished: 0, held: null };

function report(what: string, e: unknown) {
  if (e instanceof IpcUnavailableError) return;
  toast.error(typeof e === 'string' ? e : what);
}

class DownloadsStore {
  list = $state.raw<Download[]>([]);
  state = $state.raw<DownloadsState>(IDLE);

  /** By stream key, for the album page to mark its tracks with. */
  readonly byKey = $derived(new Map(this.list.map((row) => [row.key, row])));
  /** Bytes here, by id, of the files that are moving. */
  readonly progress = $derived(new Map(this.state.moving.map((m) => [m.id, m.done_bytes])));

  /** The revision `list` was asked for at, so that a burst asks once. */
  private asked = -1;

  async load() {
    try {
      this.apply(await ipc.downloadState());
    } catch (e) {
      report(t('downloads.readFailed'), e);
    }
  }

  apply(state: DownloadsState) {
    this.state = state;
    if (state.revision === this.asked) return;
    this.asked = state.revision;
    void this.fetch(state.revision);
  }

  private async fetch(revision: number) {
    try {
      const list = await ipc.downloadList();
      // A later answer may have come first.
      if (revision === this.asked) this.list = list;
    } catch (e) {
      report(t('downloads.readFailed'), e);
    }
  }

  /** Save an album or some of its tracks. Says what happened. */
  async start(
    album: { key: string; title: string },
    tracks: string[] | null,
    saveAs: { format: string | null; convert: ConvertId | null },
    artwork: string | null
  ) {
    try {
      const { added, skipped } = await ipc.downloadStart(album.key, tracks, saveAs, artwork);
      if (added === 0) {
        toast.info(skipped > 0 ? t('downloads.already') : t('downloads.nothing'));
      } else {
        toast.info(tn('downloads.saving', added, { title: album.title }));
      }
    } catch (e) {
      report(t('downloads.saveFailed'), e);
    }
  }

  pause(ids: number[] | null) {
    ipc.downloadPause(ids).catch((e) => report(t('downloads.pauseFailed'), e));
  }

  resume(ids: number[] | null) {
    ipc.downloadResume(ids).catch((e) => report(t('downloads.resumeFailed'), e));
  }

  remove(ids: number[]) {
    ipc.downloadRemove(ids).catch((e) => report(t('downloads.removeFailed'), e));
  }

  clearDone() {
    ipc.downloadClearDone().catch((e) => report(t('downloads.clearFailed'), e));
  }

  openFolder() {
    ipc.downloadOpenFolder().catch((e) => report(t('downloads.openFailed'), e));
  }
}

export const downloads = new DownloadsStore();
