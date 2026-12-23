<script lang="ts">
  /** The mini player, in four sizes.
   *
   *  One component rather than four, because the parts are the same parts —
   *  cover, title, transport, seek — and only how many of them fit changes. The
   *  mode goes on as `data-mode` and the CSS selects on it, so the differences
   *  read as a table of rules rather than as four near-identical files.
   *
   *  The small square is the one size where a part is a *hover* state as well
   *  as a part: at 220px the cover is the whole point, so it is shown alone and
   *  the panel of controls over it is revealed on hover, the way the window
   *  chrome already is. The medium square keeps the same controls on screen,
   *  where there is room for them. Both rules are in the style block.
   *
   *  The sizes it is drawn for are a contract with `os::window::mini_size`,
   *  which is where they actually live; nothing here measures the window.
   *
   *  **Previous and Next step the queue in Rust.** The queue moved out of the
   *  webviews in phase 6, so this window needs no copy of it and no relay to
   *  the main window: the arrows call the same commands every other surface
   *  calls, restart rule included.
   *
   *  There is deliberately no bit-perfect badge. It belongs on a surface with
   *  room for the tooltip that explains it, and nothing here may infer it in
   *  any case — `player.bitPerfect` is written from the engine's event alone. */

  import { t } from '../i18n/index.svelte';
  import Artwork from '../Artwork.svelte';
  import Icon from '../icons/Icon.svelte';
  import PulseMark from '../PulseMark.svelte';
  import Slider from '../Slider.svelte';
  import TransportButton from './TransportButton.svelte';
  import { ipc, IpcUnavailableError, type MiniModeId } from '../ipc';
  import { library } from '../stores/library.svelte';
  import { formatTime, player } from '../stores/player.svelte';
  import { settings } from '../stores/settings.svelte';
  import { visualizer } from '../stores/visualizer.svelte';
  import Visualizer from '../visualizer/Visualizer.svelte';
  import { inTauri } from '../tauri';

  interface Props {
    mode: MiniModeId;
  }

  let { mode }: Props = $props();

  /** Which parts this size has room for. One place, so the markup reads as
   *  "if there is room for the meta" rather than as a list of modes repeated
   *  at every block. */
  const showMeta = $derived(mode !== 'footer-sm');
  const showSeek = $derived(mode === 'square-md' || mode === 'footer');
  /** The squares put the cover behind everything; the strips sit it at the
   *  left as a tile. */
  const coverBehind = $derived(mode === 'square-sm' || mode === 'square-md');

  /** Key size per mode. The small footer is nothing but its keys, so they stay
   *  at the standard size there rather than shrinking with the window. */
  const keySize = $derived<'sm' | 'md' | 'lg'>(mode === 'square-md' ? 'lg' : 'md');

  /** The cover, from the library rather than from the playlist: the engine
   *  reports a path and knows nothing about artwork, and this window has no
   *  playlist to ask. Guarded inside the store on the path, so it stays one
   *  query per track rather than one per engine event. */
  const artworkId = $derived(library.nowPlaying?.artwork_id ?? null);
  const artist = $derived(
    player.streamNote || player.track?.artist || library.nowPlaying?.artist || t('common.unknownArtist')
  );

  const seekable = $derived(player.hasTrack && player.seekable);

  function step(action: 'previous' | 'next') {
    const command = action === 'next' ? ipc.queueNext() : ipc.queuePrevious();
    command.catch((e) => {
      if (!(e instanceof IpcUnavailableError)) console.error('queue step failed', e);
    });
  }

  function expand() {
    ipc.exitMini().catch((e) => {
      if (!(e instanceof IpcUnavailableError)) console.error('window_exit_mini failed', e);
    });
  }

  /** Ask to be closed, and let Rust decide what that means.
   *
   *  The same call the main window's close button makes: `CloseRequested`
   *  reaches the Rust handler, which hides every window to the tray or lets the
   *  close through, depending on the setting. Hiding from here instead would
   *  make this button disagree with Alt+F4. */
  async function close() {
    if (!inTauri) return;
    const { getCurrentWindow } = await import('@tauri-apps/api/window');
    await getCurrentWindow().close();
  }
</script>

<!-- The brand mark, lit from the same setting as the title bar's and the
     player's — `settings.pulseBreathing`, which already folds in reduced
     motion, so the three can never disagree. One snippet rendered in one of
     two places, because the two shapes of window have their empty space in
     different corners: see the markup below. -->
{#snippet brand()}
  <span class="brand">
    <PulseMark
      size={coverBehind ? 17 : 14}
      breathing={settings.pulseBreathing}
      glow={coverBehind}
    />
    <!-- `PulseMark` is decorative and hides itself from assistive technology,
         which is only honest if the surface names what it stands for. The
         title bar does it with the word beside the glyph; there is no room for
         it here, so it is said to screen readers alone. -->
    <span class="visually-hidden">Auvyrix</span>
  </span>
{/snippet}

<!-- The whole surface is the drag region, so the mini player is moved by its
     artwork — `deep`, not a bare `data-tauri-drag-region`, and that is the
     difference between a window that moves and one that does not. Bare, Tauri
     drags only when the element *itself* is what was clicked; here the cover
     fills the window and the panel covers the foot of it, so the click lands on
     a child every time and the window never moves. `deep` makes the subtree the
     handle. The controls keep working regardless: Tauri's walk stops at the
     first clickable element it meets, so a button, or the seek bar with its
     slider role, blocks the drag rather than swallowing the click. -->
<div class="mini" class:visual={visualizer.mini} data-mode={mode} data-tauri-drag-region="deep">
  {#if coverBehind}
    <div class="behind" aria-hidden="true">
      <Artwork {artworkId} size={320} fill radius="0" large={mode === 'square-md'} />
    </div>
  {/if}

  <!-- Over the cover rather than instead of it, so there is something there
       until its first frame, and again if it stops. -->
  {#if visualizer.mini}
    <div class="behind"><Visualizer /></div>
  {/if}

  <!-- In the squares the cover fills the frame and the top-left corner of it is
       empty, so the mark is a badge over the artwork there — glowing, because
       it is sitting on a surface that can be any colour. The strips put the
       cover at the left as a full-height tile and have no such corner, so there
       the mark leads the panel instead; that branch is below.

       Unlike the chrome beside it the badge is always on screen: the chrome is
       a pair of controls worth hiding until wanted, and this is not a control.
       `pointer-events: none` keeps the frame it sits in draggable. -->
  {#if coverBehind}
    <div class="badge">{@render brand()}</div>
  {/if}

  <!-- Window chrome, revealed on hover: at 72px tall a permanent pair of
       buttons is a quarter of the window spent on itself. -->
  <div class="chrome">
    <button class="chip" onclick={expand} title={t('mini.backToFull')} aria-label={t('mini.backToFull')}>
      <Icon name="winExpand" size={13} weight={1.4} />
    </button>
    <button
      class="chip danger"
      onclick={close}
      title={settings.closeAction === 'tray' ? t('mini.hide') : t('mini.quit')}
      aria-label={settings.closeAction === 'tray' ? t('mini.hide') : t('mini.quit')}
    >
      <Icon name="winClose" size={13} weight={1.4} />
    </button>
  </div>

  <div class="panel">
    {#if !coverBehind}
      {@render brand()}
      <div class="tile">
        <Artwork {artworkId} size={56} fill />
      </div>
    {/if}

    <div class="stack">
      {#if showMeta}
        <div class="meta">
          <span class="title truncate">{player.track?.title ?? t('player.nothing')}</span>
          <span class="sub truncate">{player.track ? artist : t('mini.openToPlay')}</span>
        </div>
      {/if}

      {#if showSeek}
        <div class="seek">
          <span class="time">{formatTime(player.displayPosition)}</span>
          <Slider
            value={player.progress}
            onInput={(r) => player.scrubTo(r)}
            onCommit={(r) => player.seekTo(r)}
            disabled={!seekable}
            label={t('player.seek')}
            size="sm"
            variant={settings.seekStyle}
            animated={player.isPlaying}
          />
          <span class="time">{formatTime(player.duration)}</span>
        </div>
      {/if}

      <div class="transport">
        <TransportButton
          label={t('player.previous')}
          size={keySize === 'lg' ? 'md' : 'sm'}
          disabled={!player.hasTrack}
          onclick={() => step('previous')}
        >
          <Icon name="prev" size={16} />
        </TransportButton>
        <TransportButton
          label={player.isPlaying ? t('common.pause') : t('common.play')}
          size={keySize}
          tone="primary"
          disabled={!player.hasTrack}
          onclick={() => player.toggle()}
        >
          <Icon name={player.isPlaying ? 'pause' : 'play'} size={keySize === 'lg' ? 20 : 17} />
        </TransportButton>
        <TransportButton
          label={t('player.next')}
          size={keySize === 'lg' ? 'md' : 'sm'}
          disabled={!player.hasTrack}
          onclick={() => step('next')}
        >
          <Icon name="next" size={16} />
        </TransportButton>
      </div>
    </div>
  </div>
</div>

<style>
  .mini {
    position: relative;
    height: 100%;
    overflow: hidden;
    /* The window is transparent and undecorated, so the rounding and the edge
       are this element's to draw. */
    border: 1px solid var(--border);
    border-radius: var(--r-lg, 14px);
    background: var(--bg-surface);
    isolation: isolate;
  }

  /* The cover, filling the window behind everything. A negative z-index child
     of an isolated parent, the same arrangement the player's backdrop uses. */
  .behind {
    position: absolute;
    inset: 0;
    z-index: -1;
  }

  /* Never allowed to shrink: it is 14-17px of glyph in a window where the flex
     line is already tight, and a squashed mark is worse than no mark. */
  .brand {
    display: block;
    flex: none;
  }

  .badge {
    position: absolute;
    top: 8px;
    left: 8px;
    z-index: 2;
    /* The corner it covers is bare artwork, which is drag region. */
    pointer-events: none;
  }

  .chrome {
    position: absolute;
    top: 6px;
    right: 6px;
    z-index: 2;
    display: flex;
    gap: 4px;
    opacity: 0;
    /* Not there to be pressed while it is not drawn: a finger does not hover
       first, and one of the two closes the window. */
    pointer-events: none;
    /* Transform and opacity only. */
    transition: opacity var(--t-fast) var(--ease-out);
  }

  :global(:root:not([data-touched])) .mini:hover .chrome,
  :global(:root:not([data-touched])) .chrome:focus-within,
  :global([data-input='touch']) .chrome {
    opacity: 1;
    pointer-events: auto;
  }

  .chip {
    display: grid;
    place-items: center;
    /* 32 at most, not the whole `--hit-min`: the smallest strip is 64px tall. */
    width: max(22px, min(32px, var(--hit-min)));
    height: max(22px, min(32px, var(--hit-min)));
    border-radius: var(--r-sm);
    /* A backing of its own: these sit over artwork, which can be any colour. */
    background: color-mix(in oklab, var(--bg-base) 72%, transparent);
    color: var(--text-muted);
    cursor: pointer;
    transition:
      background var(--t-fast) var(--ease-out),
      color var(--t-fast) var(--ease-out);
  }

  .chip:hover {
    background: var(--bg-hover);
    color: var(--text);
  }

  .chip.danger:hover {
    background: #c42b1c;
    color: #fff;
  }

  .panel {
    position: absolute;
    inset: auto 0 0 0;
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 8px 10px;
  }

  .stack {
    display: flex;
    flex-direction: column;
    gap: 6px;
    min-width: 0;
    flex: 1;
  }

  .tile {
    width: var(--mini-art, 56px);
    height: var(--mini-art, 56px);
    flex: none;
  }

  .meta {
    display: flex;
    flex-direction: column;
    min-width: 0;
  }

  .title {
    font-size: 12.5px;
    font-weight: 600;
    color: var(--text);
  }

  .sub {
    font-size: 11px;
    color: var(--text-muted);
  }

  .truncate {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .seek {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .time {
    font-size: 10.5px;
    font-variant-numeric: tabular-nums;
    color: var(--text-faint);
    flex: none;
  }

  .transport {
    display: flex;
    align-items: center;
    justify-content: center;
    gap: 8px;
  }

  /* --- the two squares: content over a scrim on the cover ---------------- */

  .mini[data-mode^='square'] .panel {
    /* A gradient rather than a flat band: the title sits over the cover's own
       colours at the bottom of the frame, which can be anything. */
    background: linear-gradient(
      to top,
      color-mix(in oklab, var(--bg-base) 94%, transparent),
      color-mix(in oklab, var(--bg-base) 78%, transparent) 62%,
      transparent
    );
    padding: 24px 12px 12px;
  }

  .mini[data-mode='square-sm'] .stack {
    gap: 4px;
  }

  .mini[data-mode='square-sm'] .title {
    font-size: 12px;
  }

  /* At 220px the artist is one line too many between the title and the keys. */
  .mini[data-mode='square-sm'] .sub {
    display: none;
  }

  .mini[data-mode='square-md'] .panel {
    padding: 32px 14px 14px;
  }

  .mini[data-mode='square-md'] .title {
    font-size: 13.5px;
  }

  /* At 220px the cover *is* the mini player, so the small square shows the
     cover alone and reveals its controls on hover — the same bargain the
     window chrome above makes, for the same reason: a permanent band of keys
     is most of a 220px window spent on itself. The medium square keeps its
     controls on screen, where there is room for them.

     Opacity only, per the motion rule, and `pointer-events` with it: while the
     panel is invisible the pointer falls through to the drag region, so the
     cover can be grabbed anywhere, and the keys cannot be clicked by someone
     who cannot see them. Keyboard users are not locked out — tabbing into the
     panel reveals it through `:focus-within`, which `pointer-events` does not
     affect. */
  .mini[data-mode='square-sm'] .panel {
    opacity: 0;
    pointer-events: none;
    transition: opacity var(--t-fast) var(--ease-out);
  }

  :global(:root:not([data-touched])) .mini[data-mode='square-sm']:hover .panel,
  :global(:root:not([data-touched])) .mini[data-mode='square-sm'] .panel:focus-within,
  :global([data-input='touch']) .mini[data-mode='square-sm'] .panel {
    opacity: 1;
    pointer-events: auto;
  }

  /* --- the two strips: cover at the left, content beside it -------------- */

  .mini[data-mode^='footer'] .panel {
    inset: 0;
  }

  /* The strips put their text straight on the window's own surface. With the
     visualiser there instead, enough of that surface comes back for the text
     to be read on. */
  .mini.visual[data-mode^='footer'] .panel {
    background: color-mix(in oklab, var(--bg-base) 58%, transparent);
  }

  .mini.visual[data-mode^='footer'] :is(.sub, .time) {
    color: var(--text);
  }

  .mini[data-mode='footer'] {
    --mini-art: 72px;
  }

  .mini[data-mode='footer'] .transport {
    /* The strip is wide enough to put the keys beside the meta rather than
       under it, which is what keeps the seek bar full width. */
    position: absolute;
    right: 10px;
    top: 50%;
    translate: 0 -50%;
  }

  .mini[data-mode='footer'] .stack {
    /* Clear of the keys parked on the right. */
    padding-right: 118px;
  }

  .mini[data-mode='footer-sm'] {
    --mini-art: 48px;
  }

  .mini[data-mode='footer-sm'] .panel {
    gap: 8px;
    padding: 8px;
  }

  /* Centred in what is left beside the cover: this mode is the cover and the
     keys and nothing else, so the keys are the whole of the right-hand side
     rather than a cluster pushed against its edge. */
  .mini[data-mode='footer-sm'] .transport {
    justify-content: center;
  }

  /* --- the strips under a finger ----------------------------------------- */

  /* With a mouse the window buttons come and go over the Next key. Here they
     stay, so they stand in a column of their own and everything else makes
     room: slightly smaller keys, and no brand mark. */
  :global([data-input='touch']) .mini[data-mode^='footer'] {
    --ctl-size-sm: 36px;
    --ctl-size: 40px;
    --ctl-size-primary: 40px;
  }

  :global([data-input='touch']) .mini[data-mode^='footer'] .chrome {
    inset: 0 4px 0 auto;
    flex-direction: column;
    justify-content: center;
    gap: 2px;
  }

  :global([data-input='touch']) .mini[data-mode='footer-sm'] .chip {
    height: 29px;
  }

  :global([data-input='touch']) .mini[data-mode^='footer'] .panel {
    padding-right: 42px;
  }

  :global([data-input='touch']) .mini[data-mode^='footer'] .panel > .brand {
    display: none;
  }

  :global([data-input='touch']) .mini[data-mode='footer'] .transport {
    right: 44px;
  }

  :global([data-input='touch']) .mini[data-mode='footer'] .stack {
    padding-right: 138px;
  }
</style>
