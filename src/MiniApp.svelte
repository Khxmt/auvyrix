<script lang="ts">
  /** Shell of the mini-player window.
   *
   *  A second document, so three things `App.svelte` does have to happen here
   *  too — and only those three. Everything else about the mini player is in
   *  `lib/player/MiniPlayer.svelte`.
   *
   *  What it deliberately does **not** do is touch the playlist. Each webview
   *  has its own copy of that store; advancing this one would move the track a
   *  second time, on top of the main window's. Previous and Next are relayed to
   *  that window instead — see `MiniPlayer.svelte`. This shell renders engine
   *  state and nothing more. */

  import MiniPlayer from './lib/player/MiniPlayer.svelte';
  import { suppressNativeContextMenu } from './lib/contextmenu';
  import { ipc, IpcUnavailableError, onMiniMode, onPlayerState } from './lib/ipc';
  import { library } from './lib/stores/library.svelte';
  import { player } from './lib/stores/player.svelte';
  import { settings } from './lib/stores/settings.svelte';

  // The appearance axes are attributes on `<html>`, and this is a different
  // `<html>`: without these the mini player would paint in the default skin
  // whatever the user chose.
  $effect(() => {
    settings.load();
  });

  $effect(() => {
    settings.apply();
  });

  // The mini player is a webview too, and its whole surface is a drag region —
  // a browser menu over the cover art is the last thing it should answer a
  // right click with. See `lib/contextmenu.ts`.
  $effect(() => suppressNativeContextMenu());

  $effect(() => {
    let unlisten: (() => void) | null = null;
    let disposed = false;

    onPlayerState((snapshot) => {
      player.applySnapshot(snapshot);
      // For the cover: the engine reports a path and knows nothing about
      // artwork. Guarded on the path inside the store, so it stays one query
      // per track rather than one per event at ~60Hz.
      library.syncNowPlaying(snapshot.track?.path ?? null);
    })
      .then((fn) => {
        if (disposed) fn();
        else unlisten = fn;
      })
      .catch((e) => console.error('player:state subscribe failed', e));

    // Not optional. The pump skips a snapshot identical to the last one it
    // sent, so a window opened while paused — or while stopped — would render
    // empty until something changed, which may be never.
    ipc
      .snapshot()
      .then((s) => {
        player.applySnapshot(s);
        library.syncNowPlaying(s.track?.path ?? null);
      })
      .catch((e) => {
        if (!(e instanceof IpcUnavailableError)) console.error('player_snapshot failed', e);
      });

    return () => {
      disposed = true;
      unlisten?.();
    };
  });

  // Choosing a different size resizes this window rather than rebuilding it, so
  // the document is never reloaded and would keep the layout it opened with.
  // On a window that has just been built this is redundant — `settings.load`
  // above reads the mode the command stored before the window existed.
  $effect(() => {
    let unlisten: (() => void) | null = null;
    let disposed = false;

    onMiniMode((mode) => (settings.miniMode = mode))
      .then((fn) => {
        if (disposed) fn();
        else unlisten = fn;
      })
      .catch((e) => console.error('window:mini-mode subscribe failed', e));

    return () => {
      disposed = true;
      unlisten?.();
    };
  });
</script>

<div class="shell" class:ready={settings.loaded}>
  <MiniPlayer mode={settings.miniMode} />
</div>

<style>
  /* The window is transparent and the mini player rounds its own surface, so
     the document behind it must not paint anything either: `body` otherwise
     carries `--bg-window` in every window, which is exactly what showed as
     four opaque corners outside the radius on all four mini sizes. `:global`
     because `<html>` and `<body>` live outside this component. */
  :global(html),
  :global(body) {
    background: transparent;
  }

  .shell {
    height: 100%;
    /* The window is transparent: the mini player draws its own rounded surface,
       and nothing paints the corners outside it. */
    background: transparent;

    /* Same one-frame fade as the main shell, for the same reason — the settings
       arrive one IPC round trip after mount and the CSP forbids an inline
       bootstrap script. */
    opacity: 0;
    transition: opacity var(--t-fast) var(--ease-out);
  }

  .shell.ready {
    opacity: 1;
  }
</style>
