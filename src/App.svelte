<script lang="ts">
  import { tick, type Component } from 'svelte';
  import TitleBar from './lib/TitleBar.svelte';
  import ToastHost from './lib/ToastHost.svelte';
  import HotkeysDialog from './lib/HotkeysDialog.svelte';
  import NavRail from './lib/NavRail.svelte';
  import NowPlayingBar from './lib/NowPlayingBar.svelte';
  import Placeholder from './lib/Placeholder.svelte';
  import SettingsView from './lib/views/SettingsView.svelte';
  import FolderView from './lib/views/FolderView.svelte';
  import SongsView from './lib/views/SongsView.svelte';
  import AlbumsView from './lib/views/AlbumsView.svelte';
  import GroupsView from './lib/views/GroupsView.svelte';
  import PlayerView from './lib/views/PlayerView.svelte';
  import QueueView from './lib/views/QueueView.svelte';
  import PlaylistsView from './lib/views/PlaylistsView.svelte';
  import DiscoverView from './lib/views/DiscoverView.svelte';
  import DownloadsView from './lib/views/DownloadsView.svelte';
  import SetupPage from './lib/setup/SetupPage.svelte';
  import NavHints from './lib/hints/NavHints.svelte';
  import LibraryBackground from './lib/LibraryBackground.svelte';
  import CoverBackdrop from './lib/player/CoverBackdrop.svelte';
  import Visualizer from './lib/visualizer/Visualizer.svelte';
  import { ipc, IpcUnavailableError, onDownloadsState, onPlayerState, type AppInfo } from './lib/ipc';
  import { player } from './lib/stores/player.svelte';
  import { playlist } from './lib/stores/playlist.svelte';
  import { library } from './lib/stores/library.svelte';
  import { settings } from './lib/stores/settings.svelte';
  import { input } from './lib/stores/input.svelte';
  import { downloads } from './lib/stores/downloads.svelte';
  import { dsp } from './lib/stores/dsp.svelte';
  import { ui } from './lib/stores/ui.svelte';
  import { visualizer } from './lib/stores/visualizer.svelte';
  import { background } from './lib/stores/background.svelte';
  import { finishBoot } from './lib/boot';
  import { tokenMs } from './lib/tokens';
  import { suppressNativeContextMenu } from './lib/contextmenu';
  import { bindHotkeys, focusSearch, mainHotkeys } from './lib/hotkeys';

  let info = $state<AppInfo | null>(null);

  /** Whether the playing cover is currently the window's background.
   *
   *  Owned here rather than by the player because it reaches past the player:
   *  under the title bar and under the nav rail, so the window has one
   *  continuous background and the artwork does not stop against a dark frame
   *  on two sides. Tied to `playerOpen`, which stays true for the exit, so the
   *  art leaves with the player rather than a frame before it. */
  const coverArt = $derived(
    ui.playerOpen && settings.artBackdrop === 'blend' && settings.artCoverBg
  );

  /** The same reach, for the visualiser. The cover stays under it until it has
   *  faded in, and comes back if it stops. */
  const visual = $derived(ui.playerOpen && visualizer.player);
  const windowArt = $derived(coverArt || visual);

  /** The setup page stands in for the app until it has been answered or
   *  skipped. Not before the settings are in, which is when that is known. */
  const settingUp = $derived(settings.loaded && !settings.setupDone);

  /** The hints come straight after it, and once. They point at the browse
   *  screens, so they wait for whatever is over those. */
  const hinting = $derived(
    ui.booted &&
      settings.loaded &&
      settings.setupDone &&
      !settings.hintsDone &&
      !ui.playerOpen &&
      !ui.hotkeysOpen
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

  $effect(() => {
    if (settings.loaded) finishBoot();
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
  // Before the screens render, not after: the lists read their row height back
  // out of the skin, and would keep the default skin's until something changed.
  $effect.pre(() => {
    settings.apply();
  });

  // After the axes: a skin's finger sizes are matched on the skin as well.
  $effect(() => input.watch());

  // Here and not where the photo is drawn: Settings shows its credit too, and
  // that page is not one the background is behind.
  $effect(() => background.watch());

  // Right click belongs to the app, not to the webview underneath it. One
  // listener for the document, like the engine subscription below, rather than
  // a handler per component. See `lib/contextmenu.ts`.
  $effect(() => suppressNativeContextMenu());

  // One subscription for the whole app. The engine sends a single coalesced
  // snapshot at ~60Hz; a listener per component would multiply that payload by
  // the number of mounted components and leak on unmount.
  $effect(() => {
    let unlisten: (() => void) | null = null;
    let disposed = false;

    // The last track the queue mirror was refreshed for. The refresh is one
    // IPC round trip; this runs at ~60Hz and must not become one per frame,
    // so it is guarded on the track changing. The path alone would miss a
    // song queued twice in a row.
    let queuedPath: string | null | undefined;
    let queuedAdvances: number | undefined;

    onPlayerState((snapshot) => {
      player.applySnapshot(snapshot);
      // Guarded on the path inside the store: this runs at ~60Hz and must not
      // become a database query per frame.
      library.syncNowPlaying(snapshot.track?.path ?? null);
      // The queue is Rust's since phase 6, and the state pump applies the
      // engine's own transitions (a gapless advance, a loop, a track that
      // ran out) to it before emitting. All that is left here is to mirror
      // the result when the track changed — once per track, not per frame.
      const path = snapshot.track?.path ?? null;
      if (path !== queuedPath || snapshot.advances !== queuedAdvances) {
        queuedPath = path;
        queuedAdvances = snapshot.advances;
        playlist.refresh();
      }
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
    // The saved repeat and shuffle modes are in the queue from launch, and
    // nothing is emitted until something plays, so they are asked for here.
    playlist.refresh();

    return () => {
      disposed = true;
      unlisten?.();
    };
  });

  // The same for what is being saved: the rail counts it on every screen.
  $effect(() => {
    let unlisten: (() => void) | null = null;
    let disposed = false;
    onDownloadsState((state) => downloads.apply(state))
      .then((fn) => {
        if (disposed) fn();
        else unlisten = fn;
      })
      .catch((e) => console.error('downloads:state subscribe failed', e));
    void downloads.load();
    return () => {
      disposed = true;
      unlisten?.();
    };
  });

  // Everything the keyboard does, quitting included. See `lib/hotkeys.ts`.
  $effect(() => bindHotkeys(mainHotkeys));

  // A search asked for by key waits here for the player to finish closing: the
  // screen under it is inert until then, and the player hands the focus back to
  // whatever opened it on the way out.
  $effect(() => {
    if (!ui.searchWanted || ui.playerOpen) return;
    ui.searchWanted = false;
    void tick().then(focusSearch);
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

<div class="shell" class:ready={settings.loaded} class:art-window={windowArt} class:backed={background.shown}>
  {#if visual}
    <div class="visual-base"></div>
  {/if}
  {#if coverArt && !(visual && visualizer.settled)}
    <CoverBackdrop closing={ui.playerExiting} />
  {/if}
  {#if visual}
    <div class="visual"><Visualizer closing={ui.playerExiting} /></div>
  {/if}

  <TitleBar version={info?.version ?? null} />
  {#if settingUp}
    <SetupPage />
  {:else}
  <div class="body">
    <NavRail />
    <main>
      {#if background.shown}
        <LibraryBackground hidden={windowArt} />
      {/if}
      <!-- `inert` while the player covers the content: the overlay is a modal
           dialog, and the browse screen behind it must not stay reachable by
           tab or by a screen reader. The wrapper exists for that attribute —
           it cannot go on `<main>`, which contains the player itself. -->
      <div class="view" class:over-backdrop={background.shown} inert={ui.playerOpen}>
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
        {:else if ui.view === 'queue'}
          <QueueView />
        {:else if ui.view === 'playlists'}
          <PlaylistsView />
        {:else if ui.view === 'discover'}
          <DiscoverView />
        {:else if ui.view === 'downloads'}
          <DownloadsView />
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
  {/if}

  {#if Bench}
    <Bench />
  {/if}
</div>

{#if ui.hotkeysOpen}
  <HotkeysDialog onClose={() => (ui.hotkeysOpen = false)} />
{/if}

{#if hinting}
  <NavHints />
{/if}

<ToastHost />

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

  /* A library page with a background: a negative-z child of `<main>`, so the
     same two things as above, but the shell keeps its own backing. */
  .shell.backed {
    isolation: isolate;
  }

  .shell.backed main {
    background: transparent;
  }

  /* The quieter text colours are chosen against a flat surface. Over a photo or
     a strong gradient they move part of the way to the full one. */
  .view.over-backdrop {
    --text-muted: var(--text-muted-backed);
    --text-faint: var(--text-faint-backed);
  }

  /* The visualiser, and what the window is made of while there is not yet a
     frame of it. Two layers because the cover, when there is one, belongs
     between them. */
  .visual-base,
  .visual {
    position: fixed;
    inset: 0;
    z-index: -1;
    pointer-events: none;
  }

  .visual-base {
    background: var(--bg-base);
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
