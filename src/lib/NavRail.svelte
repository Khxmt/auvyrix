<script lang="ts">
  import Icon from './icons/Icon.svelte';
  import type { IconName } from './icons/paths';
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
</script>

<nav class="rail" class:collapsed={ui.railCollapsed} aria-label="Primary">
  <div class="group">
    {#if !ui.railCollapsed}<p class="heading">Library</p>{/if}
    {#each library as item (item.id)}
      <button
        class="item"
        class:active={ui.view === item.id}
        onclick={() => ui.go(item.id)}
        title={ui.railCollapsed ? item.label : undefined}
        aria-current={ui.view === item.id ? 'page' : undefined}
      >
        <Icon name={item.icon} size={19} />
        {#if !ui.railCollapsed}<span class="truncate">{item.label}</span>{/if}
      </button>
    {/each}
  </div>

  <div class="group">
    {#if !ui.railCollapsed}<p class="heading">Streaming</p>{/if}
    {#each streaming as item (item.id)}
      <button
        class="item"
        class:active={ui.view === item.id}
        onclick={() => ui.go(item.id)}
        title={ui.railCollapsed ? item.label : undefined}
        aria-current={ui.view === item.id ? 'page' : undefined}
      >
        <Icon name={item.icon} size={19} />
        {#if !ui.railCollapsed}<span class="truncate">{item.label}</span>{/if}
      </button>
    {/each}
  </div>

  <div class="spacer"></div>

  <button
    class="item"
    class:active={ui.view === 'settings'}
    onclick={() => ui.go('settings')}
    title={ui.railCollapsed ? 'Settings' : undefined}
  >
    <Icon name="settings" size={19} />
    {#if !ui.railCollapsed}<span>Settings</span>{/if}
  </button>

  <button
    class="item collapse"
    onclick={() => (ui.railCollapsed = !ui.railCollapsed)}
    title={ui.railCollapsed ? 'Expand sidebar' : 'Collapse sidebar'}
    aria-label={ui.railCollapsed ? 'Expand sidebar' : 'Collapse sidebar'}
  >
    <Icon name={ui.railCollapsed ? 'chevronRight' : 'chevronLeft'} size={19} />
    {#if !ui.railCollapsed}<span>Collapse</span>{/if}
  </button>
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
    gap: 11px;
    height: var(--row-h);
    padding-inline: 10px;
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
