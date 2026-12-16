<script lang="ts">
  import type { Component } from 'svelte';
  import TitleBar from './lib/TitleBar.svelte';
  import NavRail from './lib/NavRail.svelte';
  import NowPlayingBar from './lib/NowPlayingBar.svelte';
  import Placeholder from './lib/Placeholder.svelte';
  import SettingsView from './lib/views/SettingsView.svelte';
  import FolderView from './lib/views/FolderView.svelte';
  import SongsView from './lib/views/SongsView.svelte';
  import AlbumsView from './lib/views/AlbumsView.svelte';
  import GroupsView from './lib/views/GroupsView.svelte';
  import PlayerView from './lib/views/PlayerView.svelte';
  import { ipc, IpcUnavailableError, onPlayerState, type AppInfo } from './lib/ipc';
  import { player } from './lib/stores/player.svelte';
  import { playlist } from './lib/stores/playlist.svelte';
  import { library } from './lib/stores/library.svelte';
  import { settings } from './lib/stores/settings.svelte';
  import { ui } from './lib/stores/ui.svelte';
  import { tokenMs } from './lib/tokens';

  let info = $state<AppInfo | null>(null);

  /** The phase 4 frame-rate harness, in dev builds only.
   *
   *  Imported dynamically and behind `import.meta.env.DEV` so the production
   *  bundle contains neither the panel nor the probe: a static import would
   *  put both in the graph and only tree-shake the parts Rollup could prove
   *  unreachable, which for a component is none of it. */
  let Bench = $state<Component | null>(null);

  $effect(() => {
    if (!import.meta.env.DEV) return;
    void import('./lib/bench/BenchPanel.svelte')
      .then((module) => (Bench = module.default as unknown as Component))
      .catch((e) => console.error('bench panel failed to load', e));
  });

  $effect(() => {
    ipc
      .appInfo()
      .then((i) => (info = i))
      .catch((e) => {
        // Expected when running the UI in a plain browser rather than Tauri.
        if (!(e instanceof IpcUnavailableError)) console.error('app_info failed', e);
      });
  });

  // One shell-level fetch, not one per component. Outside Tauri this leaves the
  // defaults in place and the UI still works.
  $effect(() => {
    settings.load();
  });

  // The only place the appearance attributes are written. Reading the four axes
  // here is what makes this effect re-run when any of them changes.
  $effect(() => {
    settings.apply();
  });

  // A drill-down belongs to the screen it was opened from. Leaving it open
  // behind a different screen would show an album's tracks under the Genres
  // heading the next time that screen was reached.
  $effect(() => {
    void ui.view;
    library.closeSelection();
  });

  // One subscription for the whole app. The engine sends a single coalesced
  // snapshot at ~60Hz; a listener per component would multiply that payload by
  // the number of mounted components and leak on unmount.
  $effect(() => {
    let unlisten: (() => void) | null = null;
    let disposed = false;

    onPlayerState((snapshot) => {
      const { ended } = player.applySnapshot(snapshot);
      // Guarded on the path inside the store: this runs at ~60Hz and must not
      // become a database query per frame.
      library.syncNowPlaying(snapshot.track?.path ?? null);
      // A track running out is the engine's business to report and the
      // playlist's to act on; the store itself stays presentation-only.
      // Otherwise the playlist follows the engine: it advances by itself at a
      // gapless boundary, so the index has to be re-pointed at what is now
      // playing and the next-track hint re-armed from there.
      if (ended) playlist.advanceAfterEnd();
      else playlist.syncToEngine();
    })
      .then((fn) => {
        // The effect may have been torn down while `listen` was in flight.
        if (disposed) fn();
        else unlisten = fn;
      })
      .catch((e) => console.error('player:state subscribe failed', e));

    // Seed the first render, so reopening the window mid-playback shows the
    // current track rather than waiting for the next change.
    ipc
      .snapshot()
      .then((s) => player.applySnapshot(s))
      .catch((e) => {
        if (!(e instanceof IpcUnavailableError)) console.error('player_snapshot failed', e);
      });

    return () => {
      disposed = true;
      unlisten?.();
    };
  });

  // The player's exit animation lifetime. `closePlayer` only *starts* the
  // exit; the player stays mounted (fading/dropping via its `closing`
  // class) for one `--t-med`, then unmounts. Reading the token here means
  // reduced motion — which collapses `--t-med` to 1ms — finishes at once,
  // and reopening mid-exit clears the timer through the effect cleanup.
  $effect(() => {
    if (!ui.playerExiting) return;
    const timer = setTimeout(() => ui.finishClose(), tokenMs('--t-med', 220));
    return () => clearTimeout(timer);
  });
</script>

<div class="shell" class:ready={settings.loaded}>
  <TitleBar version={info?.version ?? null} />
  <div class="body">
    <NavRail />
    <main>
      <!-- `inert` while the player covers the content: the overlay is a modal
           dialog, and the browse screen behind it must not stay reachable by
           tab or by a screen reader. The wrapper exists for that attribute —
           it cannot go on `<main>`, which contains the player itself. -->
      <div class="view" inert={ui.playerOpen}>
        {#if ui.view === 'settings'}
          <SettingsView />
        {:else if ui.view === 'songs'}
          <SongsView />
        {:else if ui.view === 'folders'}
          <FolderView />
        {:else if ui.view === 'albums'}
          <AlbumsView />
        {:else if ui.view === 'artists'}
          <GroupsView kind="artist" />
        {:else if ui.view === 'genres'}
          <GroupsView kind="genre" />
        {:else}
          <Placeholder />
        {/if}
      </div>

      <!-- The player covers the content area but not the rail or the bar, so
           the transport stays where it was and the shared-element transition
           has somewhere to start from. -->
      {#if ui.playerOpen}
        <PlayerView closing={ui.playerExiting} />
      {/if}
    </main>
  </div>
  <NowPlayingBar />

  {#if Bench}
    <Bench />
  {/if}
</div>

<style>
  .shell {
    display: flex;
    flex-direction: column;
    height: 100%;
    background: var(--bg-window);

    /* Settings arrive one IPC round-trip after mount, so a non-default skin
       would otherwise paint one frame as Aurora. The CSP forbids an inline
       bootstrap script (`script-src 'self'`, no `unsafe-inline`) and widening it
       for a cosmetic fix is not acceptable, so the shell fades in once the real
       settings have landed. See docs/settings.md. */
    opacity: 0;
    transition: opacity var(--t-fast) var(--ease-out);
  }

  .shell.ready {
    opacity: 1;
  }

  .body {
    flex: 1;
    display: flex;
    min-height: 0;
  }

  main {
    /* Positioned so the full-screen player can cover the content area and
       nothing else: the nav rail and the transport stay put behind it.
       Not a scroll container: an absolutely positioned child of a scroller
       is placed from the scroll origin, so the player would shift by
       whatever Settings had been scrolled when it opened. It is a frame. */
    position: relative;
    flex: 1;
    min-width: 0;
    overflow: hidden;
    background: var(--bg-sunken);
  }

  /* Full height, so a screen inside it can be a flex column that constrains
     its own list. A list whose parent does not bound its height stops being
     virtualized without looking any different.
     This wrapper is the scroll container for the one flowing screen
     (Settings); bounded screens fill it exactly and scroll internally, so
     they never produce a scrollbar here. The player is a sibling in
     `<main>`, outside this scroller, so its position cannot be displaced
     by a scroll position in the view underneath it. */
  .view {
    height: 100%;
    overflow-y: auto;
  }
</style>
