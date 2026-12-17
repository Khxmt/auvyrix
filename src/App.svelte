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
  import CoverBackdrop from './lib/player/CoverBackdrop.svelte';
  import {
    ipc,
    IpcUnavailableError,
    onPlayerControl,
    onPlayerState,
    type AppInfo
  } from './lib/ipc';
  import { player } from './lib/stores/player.svelte';
  import { playlist } from './lib/stores/playlist.svelte';
  import { library } from './lib/stores/library.svelte';
  import { settings } from './lib/stores/settings.svelte';
  import { dsp } from './lib/stores/dsp.svelte';
  import { ui } from './lib/stores/ui.svelte';
  import { tokenMs } from './lib/tokens';
  import { suppressNativeContextMenu } from './lib/contextmenu';

  let info = $state<AppInfo | null>(null);

  /** Whether the playing cover is currently the window's background.
   *
   *  Owned here rather than by the player because it reaches past the player:
   *  under the title bar and under the nav rail, so the window has one
   *  continuous background and the artwork does not stop against a dark frame
   *  on two sides. Tied to `playerOpen`, which stays true for the exit, so the
   *  art leaves with the player rather than a frame before it. */
  const windowArt = $derived(
    ui.playerOpen && settings.artBackdrop === 'blend' && settings.artCoverBg
  );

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

  // The DSP settings come from the same file through a store of their own, for
  // the reason the Rust side gives them their own command: they change while a
  // control is being dragged, and they have no business sharing a write path
  // with the appearance. Fetched here so the panel is never a frame of
  // defaults, wherever it is opened from.
  $effect(() => {
    dsp.load();
  });

  // The only place the appearance attributes are written. Reading the four axes
  // here is what makes this effect re-run when any of them changes.
  $effect(() => {
    settings.apply();
  });

  // Right click belongs to the app, not to the webview underneath it. One
  // listener for the document, like the engine subscription below, rather than
  // a handler per component. See `lib/contextmenu.ts`.
  $effect(() => suppressNativeContextMenu());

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

  // Transport controls relayed from the tray menu or the mini player.
  //
  // Only this window subscribes, and the event is addressed to it rather than
  // broadcast: each webview has its own copy of the playlist store, and only
  // this one holds the list being listened to. Play and pause are not here —
  // those go straight to the engine, which knows what they mean. What follows
  // the current track is the stand-in playlist's answer until phase 6's queue
  // moves it into Rust.
  $effect(() => {
    let unlisten: (() => void) | null = null;
    let disposed = false;

    onPlayerControl((action) => {
      if (action === 'next') playlist.next();
      else playlist.previous();
    })
      .then((fn) => {
        if (disposed) fn();
        else unlisten = fn;
      })
      .catch((e) => console.error('player:control subscribe failed', e));

    return () => {
      disposed = true;
      unlisten?.();
    };
  });

  /** Quit for real, past a close button that may be set to hide to the tray.
   *
   *  In-window only: a global hotkey needs the OS to register it, which is
   *  phase 6's media-key work. This is the keyboard equivalent of the tray
   *  menu's Quit, for anyone who does not want to reach for the tray to end an
   *  app they can see. */
  function onKeyDown(event: KeyboardEvent) {
    if (!event.ctrlKey || event.key.toLowerCase() !== 'q') return;
    event.preventDefault();
    ipc.quit().catch((e) => {
      if (!(e instanceof IpcUnavailableError)) console.error('window_quit failed', e);
    });
  }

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

<svelte:window onkeydown={onKeyDown} />

<div class="shell" class:ready={settings.loaded} class:art-window={windowArt}>
  {#if windowArt}
    <CoverBackdrop closing={ui.playerExiting} />
  {/if}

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

      <!-- The player covers the content area but not the rail, so navigating
           out of it is still possible; the bar below is hidden for as long as
           it is up (see below). -->
      {#if ui.playerOpen}
        <PlayerView closing={ui.playerExiting} />
      {/if}
    </main>
  </div>

  <!-- Hidden while the player is up: the player carries the same transport, and
       two live sets of prev/play/next for one track is one too many.
       Gated on `playerOpen` rather than on `playerExiting`, so the bar comes
       back on the same flush the player unmounts — remounting it when the exit
       *starts* would grow the content area and resize the player's artwork
       half-way through its fade. On the way in it unmounts in the same flush
       the player mounts, so the hero's destination is already at its final
       size when `playSharedArt` measures it, and the origin captured from the
       bar's thumbnail is still the rectangle the cover was visibly in. -->
  {#if !ui.playerOpen}
    <NowPlayingBar />
  {/if}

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

  /* The cover reaching the window's edges.
     The shell stops painting the window backing and hands it to the surfaces
     above the art as a scrim instead: enough of it for the rail's labels and
     the title bar's controls to stay readable, little enough that the art is
     plainly behind them. One scrim, not two, which is why the shell's own
     background goes rather than being painted under theirs.
     `isolation` because the backdrop is a negative-z child: without a
     stacking context here it would paint behind the window's background and
     never be seen. */
  .shell.art-window {
    background: transparent;
    isolation: isolate;
    --bg-window: color-mix(in oklab, var(--bg-base) 62%, transparent);
  }

  .shell.art-window main {
    background: transparent;
  }

  /* The player above it is transparent now, so the screen it covers has to go
     — otherwise a track list shows through the artwork. It fades rather than
     vanishing, over the same `--t-med` the player takes to arrive and leave,
     so closing the player brings the browse screen back with it. */
  .shell.art-window .view {
    opacity: 0;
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
    transition: opacity var(--t-med) var(--ease-out);
  }
</style>
