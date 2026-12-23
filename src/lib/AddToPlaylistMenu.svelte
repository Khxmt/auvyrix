<script lang="ts">
  /** The 3-dot menu on a track row: add that track to a saved playlist.
   *
   *  Same popup mechanics as `Menu.svelte` — fixed positioning from the
   *  trigger's rect, portalled to `<body>` so it clears the shell's stacking
   *  contexts, capture-phase outside click that swallows the dismissing click
   *  — but its items are actions rather than a radio choice, so it has its
   *  own `role="menu"` items and cannot reuse the radio-only `Menu`.
   *
   *  The playlist list is read fresh on open, so a playlist created a moment
   *  ago in Playlists is on the menu. Adding appends one track through the
   *  same `playlist_add` command the Playlists screen uses; "New playlist…"
   *  creates a playlist with this track as its first entry, because a user
   *  with no playlists yet still needs somewhere to put the song. */

  import { t } from './i18n/index.svelte';
  import { tick } from 'svelte';
  import Icon from './icons/Icon.svelte';
  import { ipc, IpcUnavailableError, type PlaylistSummary, type QueueItem } from './ipc';
  import { captureOrigin } from './shared-art';
  import { toast } from './stores/toast.svelte';

  interface Props {
    /** The 3-dot button, measured to place the panel. */
    anchor: HTMLElement | null;
    /** The track being added. */
    item: QueueItem;
    onClose: () => void;
    /** Told after the add/create succeeds; the visible confirmation is the
     *  toast this menu raises. Callers may use it to clear an inline error. */
    onAdded: (message: string) => void;
  }

  let { anchor, item, onClose, onAdded }: Props = $props();

  const GAP = 8;
  const EDGE = 8;

  let playlists = $state<PlaylistSummary[]>([]);
  let loaded = $state(false);
  let error = $state<string | null>(null);
  let busy = $state(false);
  let creating = $state(false);
  let newName = $state('');
  let panel = $state<HTMLElement | undefined>(undefined);
  let nameInput = $state<HTMLInputElement | undefined>(undefined);
  let left = $state(0);
  let top = $state(0);
  let placed = $state(false);

  $effect(() => {
    let live = true;
    ipc
      .playlistList()
      .then((lists) => {
        if (live) playlists = lists;
      })
      .catch((e) => {
        if (!live || e instanceof IpcUnavailableError) return;
        error = t('playlist.loadFailedWhy', { reason: e instanceof Error ? e.message : String(e) });
      })
      .finally(() => {
        if (live) loaded = true;
      });
    return () => {
      live = false;
    };
  });

  /** Place below the trigger, right-aligned, flipping above when it would
   *  run off the bottom. */
  async function place() {
    const rect = captureOrigin(anchor);
    if (!rect || !panel) return;
    await tick();
    const { offsetWidth: w, offsetHeight: h } = panel;
    const below = rect.y + rect.height + GAP;
    const above = rect.y - GAP - h;
    top = below + h <= window.innerHeight - EDGE ? below : Math.max(EDGE, above);
    left = Math.min(
      Math.max(rect.x + rect.width - w, EDGE),
      Math.max(EDGE, window.innerWidth - w - EDGE)
    );
    placed = true;
  }

  $effect(() => {
    void anchor;
    void loaded;
    void creating;
    void error;
    void place();
  });

  function portal(node: HTMLElement) {
    document.body.appendChild(node);
    return () => node.remove();
  }

  // Outside click: the same capture-phase dismissal as `Menu.svelte` — the
  // press closes the menu and is swallowed so it does not also activate the
  // row underneath.
  $effect(() => {
    function swallow(ev: MouseEvent) {
      window.removeEventListener('pointercancel', cancel, true);
      ev.stopPropagation();
      ev.preventDefault();
    }

    function cancel() {
      window.removeEventListener('click', swallow, true);
    }

    function onPointerDown(e: PointerEvent) {
      const target = e.target;
      if (!(target instanceof Node)) return;
      if (panel?.contains(target) || anchor?.contains(target)) return;

      window.addEventListener('click', swallow, { capture: true, once: true });
      window.addEventListener('pointercancel', cancel, { capture: true, once: true });
      e.stopPropagation();
      onClose();
    }

    window.addEventListener('pointerdown', onPointerDown, true);
    return () => window.removeEventListener('pointerdown', onPointerDown, true);
  });

  /** Focus inside the panel once it exists, so the keyboard starts on the
   *  first playlist (or in the name field while creating). */
  $effect(() => {
    if (!placed || !panel) return;
    void loaded;
    void playlists.length;
    if (creating) {
      nameInput?.focus();
      return;
    }
    panel.querySelector<HTMLElement>('[role="menuitem"]:not(:disabled)')?.focus();
  });

  function report(what: string, e: unknown) {
    if (e instanceof IpcUnavailableError) {
      onClose();
      return;
    }
    toast.error(`${what}: ${e instanceof Error ? e.message : String(e)}`);
  }

  async function addTo(list: PlaylistSummary) {
    if (busy) return;
    busy = true;
    try {
      await ipc.playlistAdd(list.id, [item]);
      const message = t('playlist.added', { track: item.title, playlist: list.name });
      toast.success(message);
      onAdded(message);
      onClose();
    } catch (e) {
      report(t('playlist.addFailed'), e);
    } finally {
      busy = false;
    }
  }

  async function create() {
    const name = newName.trim();
    if (!name || busy) return;
    busy = true;
    try {
      await ipc.playlistCreate(name, [item]);
      const message = t('playlist.createdWith', { playlist: name, track: item.title });
      toast.success(message);
      onAdded(message);
      onClose();
    } catch (e) {
      report(t('playlist.createFailed'), e);
    } finally {
      busy = false;
    }
  }

  async function beginCreating() {
    creating = true;
    await tick();
    nameInput?.focus();
  }

  function close() {
    anchor?.focus();
    onClose();
  }

  function onPanelKeyDown(e: KeyboardEvent) {
    if (e.key === 'Escape') {
      e.preventDefault();
      e.stopPropagation();
      close();
      return;
    }
    if (e.key === 'Tab') {
      onClose();
      return;
    }
    if (creating || !panel) return;
    if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      const items = [...panel.querySelectorAll<HTMLElement>('[role="menuitem"]:not(:disabled)')];
      if (items.length === 0) return;
      const at = items.indexOf(document.activeElement as HTMLElement);
      const step = e.key === 'ArrowDown' ? 1 : -1;
      const next =
        at < 0
          ? items[step === 1 ? 0 : items.length - 1]
          : items[(at + step + items.length) % items.length];
      e.preventDefault();
      next?.focus();
    }
  }
</script>

<svelte:window onresize={() => void place()} />

<div
  bind:this={panel}
  {@attach portal}
  class="menu"
  class:placed
  role="menu"
  tabindex="-1"
  aria-label={t('playlist.add')}
  style:left="{left}px"
  style:top="{top}px"
  onkeydown={onPanelKeyDown}
>
  <p class="heading">{t('playlist.addTrackTo', { track: item.title })}</p>

  {#if !loaded}
    <p class="hint">{t('playlist.loading')}</p>
  {:else if playlists.length === 0}
    <p class="hint">{t('playlist.none')}</p>
  {:else}
    {#each playlists as list (list.id)}
      <button
        class="item"
        role="menuitem"
        disabled={busy}
        onclick={() => addTo(list)}
        title={t('playlist.addTo', { playlist: list.name })}
      >
        <Icon name="playlist" size={15} />
        <span class="label truncate">{list.name}</span>
        <span class="count">{list.track_count}</span>
      </button>
    {/each}
  {/if}

  {#if error}
    <p class="error" role="alert">{error}</p>
  {/if}

  {#if loaded}
    <div class="sep" aria-hidden="true"></div>
    {#if creating}
      <form
        class="new"
        onsubmit={(e) => {
          e.preventDefault();
          void create();
        }}
      >
        <input
          bind:this={nameInput}
          bind:value={newName}
          class="name"
          type="text"
          placeholder={t('playlist.name')}
          aria-label={t('playlist.newName')}
          spellcheck="false"
          disabled={busy}
          onkeydown={(e) => {
            if (e.key === 'Escape') {
              e.preventDefault();
              e.stopPropagation();
              creating = false;
              newName = '';
            }
          }}
        />
        <button class="create" type="submit" disabled={busy || newName.trim() === ''}>
          {t('common.create')}
        </button>
      </form>
    {:else}
      <button class="item" role="menuitem" disabled={busy} onclick={beginCreating}>
        <Icon name="plus" size={15} />
        <span class="label">{t('playlist.new')}</span>
      </button>
    {/if}
  {/if}
</div>

<style>
  .menu {
    position: fixed;
    z-index: var(--z-popup);
    width: max-content;
    min-width: 220px;
    max-width: 300px;
    padding: 5px;
    display: flex;
    flex-direction: column;
    gap: 1px;
    border: 1px solid var(--border);
    border-radius: var(--r-md);
    background: var(--bg-surface);
    box-shadow: var(--shadow-2);
    opacity: 0;
    transition:
      opacity var(--t-fast) var(--ease-out),
      transform var(--t-fast) var(--ease-out);
    transform: scale(0.96);
    transform-origin: top right;
  }

  .menu.placed {
    opacity: 1;
    transform: none;
  }

  .heading {
    margin: 0;
    padding: 4px 10px 6px 6px;
    font-size: 11.5px;
    color: var(--text-faint);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .item {
    display: flex;
    align-items: center;
    gap: 8px;
    width: 100%;
    padding: 0 10px 0 6px;
    height: 32px;
    border-radius: var(--r-sm);
    background: transparent;
    color: var(--text-muted);
    font-size: 12.5px;
    text-align: left;
    white-space: nowrap;
    transition:
      background var(--t-fast) var(--ease-out),
      color var(--t-fast) var(--ease-out);
  }

  .item:hover:not(:disabled),
  .item:focus-visible {
    background: var(--bg-hover);
    color: var(--text);
    outline: none;
  }

  .item:disabled {
    opacity: 0.5;
  }

  .label {
    min-width: 0;
    flex: 1;
  }

  .count {
    flex: none;
    font-size: 11px;
    color: var(--text-faint);
    font-variant-numeric: tabular-nums;
  }

  .hint {
    margin: 0;
    padding: 6px 10px;
    font-size: 12px;
    color: var(--text-faint);
  }

  .error {
    margin: 4px 6px;
    padding: 6px 8px;
    border-radius: var(--r-sm);
    background: color-mix(in oklab, var(--danger) 14%, transparent);
    color: var(--danger);
    font-size: 11.5px;
    white-space: normal;
  }

  .sep {
    height: 1px;
    margin: 4px 6px;
    background: var(--border);
  }

  .new {
    display: flex;
    gap: 6px;
    padding: 2px;
  }

  .name {
    flex: 1;
    min-width: 0;
    height: 30px;
    padding-inline: 8px;
    border: 1px solid var(--border);
    border-radius: var(--r-sm);
    background: var(--bg-base);
    color: var(--text);
    font-size: 12.5px;
  }

  .name:focus {
    border-color: var(--accent);
    outline: none;
  }

  .create {
    flex: none;
    height: 30px;
    padding-inline: 10px;
    border: 1px solid var(--border);
    border-radius: var(--r-sm);
    background: var(--bg-surface);
    color: var(--text);
    font-size: 12px;
  }

  .create:hover:not(:disabled) {
    background: var(--bg-hover);
  }

  .create:disabled {
    opacity: 0.45;
  }

  .truncate {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
</style>
