<script lang="ts">
  import Icon from './icons/Icon.svelte';
  import { iconTint } from './icons/colors';
  import type { IconName } from './icons/paths';
  import { settings } from './stores/settings.svelte';
  import { ui, type ViewId } from './stores/ui.svelte';

  interface NavItem {
    id: ViewId;
    label: string;
    icon: IconName;
  }

  const library: NavItem[] = [
    { id: 'songs', label: 'Songs', icon: 'track' },
    { id: 'albums', label: 'Albums', icon: 'album' },
    { id: 'artists', label: 'Artists', icon: 'artist' },
    { id: 'genres', label: 'Genres', icon: 'genre' },
    { id: 'folders', label: 'Folders', icon: 'folder' },
    { id: 'playlists', label: 'Playlists', icon: 'playlist' },
    { id: 'queue', label: 'Queue', icon: 'queue' }
  ];

  const streaming: NavItem[] = [
    { id: 'radio', label: 'Radio', icon: 'radio' },
    { id: 'podcasts', label: 'Podcasts', icon: 'podcast' },
    { id: 'servers', label: 'Servers', icon: 'server' }
  ];

  /** The streaming pages the user has chosen to show. Streaming is phase 7
   *  and unbuilt, so all three are hidden by default (Settings → Streaming);
   *  showing one puts its placeholder page in the rail. The whole group,
   *  heading included, goes away when nothing is left to show. */
  const visibleStreaming = $derived(
    streaming.filter((item) =>
      item.id === 'radio'
        ? settings.streamingShowRadio
        : item.id === 'podcasts'
          ? settings.streamingShowPodcasts
          : settings.streamingShowServers
    )
  );

  /** The icon's own colour, or null to follow the row's text.
   *
   *  Returned as a value for `--tint` rather than branching in CSS: the hue is
   *  per icon, so no stylesheet rule could know it, and Svelte drops the
   *  property entirely when this is null — which is what puts the icon back on
   *  `currentColor` and keeps the active row accent-coloured. */
  function tint(icon: IconName): string | null {
    return settings.iconColors ? iconTint(icon) : null;
  }
</script>

<nav class="rail" class:collapsed={ui.railCompact} aria-label="Primary">
  <div class="group">
    {#if !ui.railCompact}<p class="heading">Library</p>{/if}
    {#each library as item (item.id)}
      <button
        class="item"
        class:active={ui.view === item.id}
        onclick={() => ui.go(item.id)}
        title={ui.railCompact ? item.label : undefined}
        aria-current={ui.view === item.id ? 'page' : undefined}
      >
        <span class="mark" style:--tint={tint(item.icon)}>
          <Icon name={item.icon} size={19} />
        </span>
        {#if !ui.railCompact}<span class="truncate">{item.label}</span>{/if}
      </button>
    {/each}
  </div>

  {#if visibleStreaming.length > 0}
  <div class="group">
    {#if !ui.railCompact}<p class="heading">Streaming</p>{/if}
    {#each visibleStreaming as item (item.id)}
      <button
        class="item"
        class:active={ui.view === item.id}
        onclick={() => ui.go(item.id)}
        title={ui.railCompact ? item.label : undefined}
        aria-current={ui.view === item.id ? 'page' : undefined}
      >
        <span class="mark" style:--tint={tint(item.icon)}>
          <Icon name={item.icon} size={19} />
        </span>
        {#if !ui.railCompact}<span class="truncate">{item.label}</span>{/if}
      </button>
    {/each}
  </div>
  {/if}

  <div class="spacer"></div>

  <button
    class="item"
    class:active={ui.view === 'settings'}
    onclick={() => ui.go('settings')}
    title={ui.railCompact ? 'Settings' : undefined}
  >
    <span class="mark" style:--tint={tint('settings')}>
      <Icon name="settings" size={19} />
    </span>
    {#if !ui.railCompact}<span>Settings</span>{/if}
  </button>

  <!-- Not offered while the window itself is what keeps the rail narrow: there
       is no room to expand into, so the button would do nothing. -->
  {#if !ui.windowNarrow}
  <button
    class="item collapse"
    onclick={() => (ui.railCollapsed = !ui.railCollapsed)}
    title={ui.railCompact ? 'Expand sidebar' : 'Collapse sidebar'}
    aria-label={ui.railCompact ? 'Expand sidebar' : 'Collapse sidebar'}
  >
    <span class="mark">
      <Icon name={ui.railCompact ? 'chevronRight' : 'chevronLeft'} size={19} />
    </span>
    {#if !ui.railCompact}<span>Collapse</span>{/if}
  </button>
  {/if}
</nav>

<style>
  .rail {
    width: var(--rail-w);
    flex: none;
    display: flex;
    flex-direction: column;
    gap: 2px;
    padding: 10px 8px;
    background: var(--bg-window);
    border-right: 1px solid var(--border);
    overflow-y: auto;
    overflow-x: hidden;
    transition: width var(--t-med) var(--ease-out);
  }

  .rail.collapsed {
    width: var(--rail-w-min);
  }

  .group {
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .group + .group {
    margin-top: 14px;
  }

  .heading {
    margin: 6px 0 4px;
    padding-inline: 10px;
    font-size: 10.5px;
    font-weight: 700;
    letter-spacing: 0.09em;
    text-transform: uppercase;
    color: var(--text-faint);
  }

  .item {
    position: relative;
    display: flex;
    align-items: center;
    gap: 8px;
    height: var(--row-h);
    padding-inline: 7px;
    border-radius: var(--r-sm);
    color: var(--text-muted);
    font-size: 13.5px;
    font-weight: 500;
    white-space: nowrap;
    transition:
      background var(--t-fast) var(--ease-out),
      color var(--t-fast) var(--ease-out),
      scale var(--t-fast) var(--ease-spring);
  }

  .collapsed .item {
    justify-content: center;
    padding-inline: 0;
  }

  .item:hover {
    background: var(--bg-hover);
    color: var(--text);
  }

  .item:active {
    background: var(--bg-press);
    scale: var(--press-scale);
  }

  .item.active {
    background: var(--bg-selected);
    color: var(--accent);
  }

  /* The icon sits on its own square rather than loose against the label: it
     gives the glyph a hit-sized field to grow into on hover, and a surface the
     active row can tint, which is what reads as a selected icon at 19px when
     a colour change alone barely does.
     `--tint` is set per item only when the icon-colours setting is on; without
     it the glyph inherits the row's colour, so the rail stays monochrome and
     the active row stays accent-coloured. */
  .mark {
    flex: none;
    display: grid;
    place-items: center;
    width: 26px;
    height: 26px;
    border-radius: var(--r-xs);
    color: var(--tint, inherit);
    transition: scale var(--t-fast) var(--ease-spring);
  }

  .item:hover .mark {
    scale: 1.08;
  }

  .item.active .mark {
    /* Mixed from the icon's own colour when it has one, so a tinted icon gets
       a field of the same hue instead of a teal one. */
    background: color-mix(in oklab, var(--tint, var(--accent)) 16%, transparent);
  }

  /* The collapse control is chrome, not a destination: no field behind it and
     no colour of its own, so it stays clearly apart from the nav items. */
  .collapse .mark {
    width: auto;
    height: auto;
  }

  /* Accent marker on the active item, animated from the centre out. */
  .item.active::before {
    content: '';
    position: absolute;
    left: 0;
    top: 50%;
    width: 3px;
    height: 18px;
    translate: 0 -50%;
    border-radius: 0 var(--r-full) var(--r-full) 0;
    background: var(--accent);
    animation: marker var(--t-med) var(--ease-spring);
  }

  @keyframes marker {
    from {
      scale: 1 0.2;
      opacity: 0;
    }
    to {
      scale: 1 1;
      opacity: 1;
    }
  }

  .spacer {
    flex: 1;
    min-height: 16px;
  }

  .collapse {
    color: var(--text-faint);
  }
</style>
