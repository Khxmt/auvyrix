<script lang="ts">
  import Icon from './icons/Icon.svelte';
  import Menu, { type MenuItem } from './Menu.svelte';
  import { ipc, IpcUnavailableError, type MiniModeId } from './ipc';
  import { settings } from './stores/settings.svelte';
  import { inTauri } from './tauri';

  interface Props {
    /** Reported by the Rust side; null until the IPC round-trip completes. */
    version?: string | null;
  }

  let { version = null }: Props = $props();

  let maximized = $state(false);

  /** The mini-player size popup, and the button it hangs off. */
  let miniOpen = $state(false);
  let miniButton = $state<HTMLButtonElement | undefined>(undefined);

  /** The four sizes, labelled with their dimensions.
   *
   *  The dimensions are in the labels because the whole choice is how much
   *  screen the player takes, and "small square" alone does not say. They match
   *  `os::window::mini_size`, which is where the sizes actually live. */
  const miniItems: MenuItem<MiniModeId>[] = [
    { value: 'square-sm', label: 'Small square · 220 × 220' },
    { value: 'square-md', label: 'Medium square · 320 × 320' },
    { value: 'footer', label: 'Footer strip · 420 × 96' },
    { value: 'footer-sm', label: 'Small footer · 280 × 72' }
  ];

  /** Close is **not** handled here beyond asking for it.
   *
   *  `w.close()` raises `CloseRequested`, which Rust answers — hiding to the
   *  tray or letting the close through, depending on the setting. Calling
   *  `hide()` from here instead would leave Alt+F4 and a close from the taskbar
   *  doing something different from the button, because the webview never sees
   *  those. */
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

  /** Keep the maximize glyph honest.
   *
   *  The state was previously read back only inside the toggle, so maximizing
   *  by double-clicking the drag region — or restoring from the taskbar — left
   *  the button showing the wrong one of the two.  */
  $effect(() => {
    if (!inTauri) return;
    let unlisten: (() => void) | null = null;
    let disposed = false;

    void import('@tauri-apps/api/window').then(async ({ getCurrentWindow }) => {
      const w = getCurrentWindow();
      maximized = await w.isMaximized();
      const stop = await w.onResized(async () => (maximized = await w.isMaximized()));
      if (disposed) stop();
      else unlisten = stop;
    });

    return () => {
      disposed = true;
      unlisten?.();
    };
  });

  function chooseMini(mode: MiniModeId) {
    miniOpen = false;
    // Stored Rust-side by the same command, so this is the local copy keeping
    // the popup's tick in step rather than a second write.
    settings.miniMode = mode;
    ipc.enterMini(mode).catch((e) => {
      if (!(e instanceof IpcUnavailableError)) console.error('window_enter_mini failed', e);
    });
  }
</script>

<!-- `deep` for the same reason as the mini player's surface: bare, the strip
     drags only where the click lands on the strip itself, and the brand's own
     text and icon are children that block it. The window buttons are buttons,
     so Tauri's walk stops at them and a click is still a click. -->
<header class="titlebar" data-tauri-drag-region="deep">
  <div class="brand" title={version ? `Auvyrix ${version}` : 'Auvyrix'}>
    <Icon name="waveform" size={16} weight={2} />
    <span>Auvyrix</span>
    {#if version}<span class="version">{version}</span>{/if}
  </div>

  <div class="controls">
    <button
      bind:this={miniButton}
      class="ctl"
      onclick={() => (miniOpen = !miniOpen)}
      title="Mini player"
      aria-label="Mini player"
      aria-haspopup="menu"
      aria-expanded={miniOpen}
    >
      <Icon name="winMini" size={16} weight={1.3} />
    </button>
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

{#if miniOpen}
  <!-- The same popup the transport's repeat and shuffle keys use: a radio group
       with a tick on the size in effect, placed from the trigger's viewport
       rect, dismissed by a scrim, Escape or Tab. -->
  <Menu
    anchor={miniButton ?? null}
    items={miniItems}
    value={settings.miniMode}
    onChoose={chooseMini}
    onClose={() => (miniOpen = false)}
    label="Mini player size"
  />
{/if}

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

  /* Above the open menu's dismiss scrim (80), the same as the transport keys
     that open one. The scrim covers the whole window, this button included, so
     without this a click on the open button would land on the scrim, close the
     menu, and then re-open it as the click resolved onto the button
     underneath — the button would look like it did nothing. The panel (81)
     sits below the title bar, clear of it. */
  .ctl[aria-expanded='true'] {
    position: relative;
    z-index: 82;
    background: var(--bg-hover);
    color: var(--text);
  }
</style>
