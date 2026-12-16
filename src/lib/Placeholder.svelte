<script lang="ts">
  import Icon from './icons/Icon.svelte';
  import type { IconName } from './icons/paths';
  import { ui, type ViewId } from './stores/ui.svelte';

  /** Views that still have no real screen, with the phase that replaces each one.
   *  Settings is absent because it is a real screen now; the type excludes it so
   *  that promoting another view means deleting its entry here and getting a
   *  compile error until the route exists. */
  type PendingView = Exclude<
    ViewId,
    'settings' | 'songs' | 'folders' | 'albums' | 'artists' | 'genres'
  >;

  const views: Record<PendingView, { title: string; icon: IconName; blurb: string; phase: number }> = {
    playlists: { title: 'Playlists', icon: 'playlist', blurb: 'Saved and imported playlists.', phase: 6 },
    queue: { title: 'Queue', icon: 'queue', blurb: 'What plays next.', phase: 6 },
    radio: { title: 'Radio', icon: 'radio', blurb: 'Thousands of stations, no account needed.', phase: 7 },
    podcasts: { title: 'Podcasts', icon: 'podcast', blurb: 'Subscribe by feed URL and listen offline.', phase: 7 },
    servers: { title: 'Servers', icon: 'server', blurb: 'Stream from your own Subsonic or DLNA server.', phase: 7 }
  };

  /** Narrows rather than casts, so adding a real screen without removing its
   *  entry above is a type error here instead of a dead branch. */
  function isPending(view: ViewId): view is PendingView {
    return (
      view !== 'settings' &&
      view !== 'songs' &&
      view !== 'folders' &&
      view !== 'albums' &&
      view !== 'artists' &&
      view !== 'genres'
    );
  }

  const v = $derived(isPending(ui.view) ? views[ui.view] : undefined);
</script>

<!-- `v` is undefined only for the views App routes to a real screen before
     reaching here. The guard exists to satisfy the type, not the UI. -->
{#if v}
  <div class="placeholder">
    <div class="mark">
      <Icon name={v.icon} size={40} weight={1.4} />
    </div>
    <h1>{v.title}</h1>
    <p class="blurb">{v.blurb}</p>
    <span class="chip">Arrives in phase {v.phase}</span>
  </div>
{/if}

<style>
  .placeholder {
    height: 100%;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 10px;
    padding: 32px;
    text-align: center;
    animation: rise var(--t-slow) var(--ease-out);
  }

  @keyframes rise {
    from {
      opacity: 0;
      translate: 0 10px;
    }
    to {
      opacity: 1;
      translate: 0 0;
    }
  }

  .mark {
    display: grid;
    place-items: center;
    width: 84px;
    height: 84px;
    margin-bottom: 6px;
    border-radius: var(--r-xl);
    background: var(--bg-surface);
    border: 1px solid var(--border);
    color: var(--accent);
  }

  h1 {
    font-size: 22px;
  }

  .blurb {
    margin: 0;
    max-width: 38ch;
    color: var(--text-muted);
  }

  .chip {
    margin-top: 6px;
    padding: 4px 11px;
    border-radius: var(--r-full);
    background: var(--bg-surface);
    border: 1px solid var(--border);
    font-size: 11.5px;
    font-weight: 600;
    color: var(--text-faint);
  }
</style>
