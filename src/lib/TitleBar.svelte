<script lang="ts">
  import Icon from './icons/Icon.svelte';
  import { inTauri } from './tauri';

  interface Props {
    /** Reported by the Rust side; null until the IPC round-trip completes. */
    version?: string | null;
  }

  let { version = null }: Props = $props();

  let maximized = $state(false);

  /** Window controls are no-ops outside Tauri so `vite dev` still runs in a browser. */
  async function win(action: 'minimize' | 'toggleMaximize' | 'close') {
    if (!inTauri) return;
    const { getCurrentWindow } = await import('@tauri-apps/api/window');
    const w = getCurrentWindow();
    if (action === 'minimize') await w.minimize();
    else if (action === 'close') await w.close();
    else {
      await w.toggleMaximize();
      maximized = await w.isMaximized();
    }
  }
</script>

<header class="titlebar" data-tauri-drag-region>
  <div class="brand" data-tauri-drag-region title={version ? `Auvyrix ${version}` : 'Auvyrix'}>
    <Icon name="waveform" size={16} weight={2} />
    <span>Auvyrix</span>
    {#if version}<span class="version">{version}</span>{/if}
  </div>

  <div class="controls">
    <button class="ctl" onclick={() => win('minimize')} title="Minimize" aria-label="Minimize">
      <Icon name="winMinimize" size={16} weight={1.3} />
    </button>
    <button
      class="ctl"
      onclick={() => win('toggleMaximize')}
      title={maximized ? 'Restore' : 'Maximize'}
      aria-label={maximized ? 'Restore' : 'Maximize'}
    >
      <Icon name={maximized ? 'winRestore' : 'winMaximize'} size={16} weight={1.3} />
    </button>
    <button class="ctl danger" onclick={() => win('close')} title="Close" aria-label="Close">
      <Icon name="winClose" size={16} weight={1.3} />
    </button>
  </div>
</header>

<style>
  .titlebar {
    height: var(--titlebar-h);
    display: flex;
    align-items: center;
    justify-content: space-between;
    background: var(--bg-window);
    border-bottom: 1px solid var(--border);
    flex: none;
  }

  .brand {
    display: flex;
    align-items: center;
    gap: 8px;
    padding-inline: 12px;
    font-size: 12px;
    font-weight: 600;
    letter-spacing: 0.02em;
    color: var(--text-muted);
    pointer-events: none; /* let the drag region own the whole strip */
  }

  .brand :global(svg) {
    color: var(--accent);
  }

  .version {
    font-weight: 500;
    font-variant-numeric: tabular-nums;
    color: var(--text-faint);
  }

  .controls {
    display: flex;
    height: 100%;
  }

  .ctl {
    width: 46px;
    display: grid;
    place-items: center;
    color: var(--text-muted);
    transition: background var(--t-fast) var(--ease-out), color var(--t-fast) var(--ease-out);
  }

  .ctl:hover {
    background: var(--bg-hover);
    color: var(--text);
  }

  .ctl.danger:hover {
    background: #c42b1c;
    color: #fff;
  }

  .ctl:focus-visible {
    outline-offset: -2px;
  }
</style>
