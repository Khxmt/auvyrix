<script lang="ts">
  import { t, type MessageKey } from './i18n/index.svelte';
  import Icon from './icons/Icon.svelte';
  import type { IconName } from './icons/paths';
  import { ui, type ViewId } from './stores/ui.svelte';

  /** Views that still have no real screen, with the phase that replaces each one.
   *  Settings is absent because it is a real screen now; the type excludes it so
   *  that promoting another view means deleting its entry here and getting a
   *  compile error until the route exists. */
  type PendingView = Exclude<
    ViewId,
    'settings' | 'songs' | 'folders' | 'albums' | 'artists' | 'genres' | 'discover' | 'downloads'
  >;

  const views: Record<PendingView, { title: MessageKey; icon: IconName; blurb: MessageKey; phase: number }> = {
    playlists: { title: 'nav.playlists', icon: 'playlist', blurb: 'placeholder.playlists', phase: 6 },
    queue: { title: 'nav.queue', icon: 'queue', blurb: 'placeholder.queue', phase: 6 },
    radio: { title: 'nav.radio', icon: 'radio', blurb: 'placeholder.radio', phase: 7 },
    podcasts: { title: 'nav.podcasts', icon: 'podcast', blurb: 'placeholder.podcasts', phase: 7 },
    servers: { title: 'nav.servers', icon: 'server', blurb: 'placeholder.servers', phase: 7 }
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
      view !== 'genres' &&
      view !== 'discover' &&
      view !== 'downloads'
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
    <h1>{t(v.title)}</h1>
    <p class="blurb">{t(v.blurb)}</p>
    <span class="chip">{t('placeholder.arrives', { phase: v.phase })}</span>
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
