<script lang="ts">
  /** View and edit one file’s tags — the main player’s ⋯ menu.
   *
   *  Opened on whatever is playing and seeded from [`ipc.trackTags`], which
   *  reads the file itself, so an unscanned file still shows its real tags.
   *  Saving goes through `library_update_tags`: the file is rewritten unless
   *  it is the loaded track, in which case the rewrite waits for it to unload
   *  and the result comes back `deferred` (the library row is updated either
   *  way, and [`onSaved`] lets the caller refresh it). Directory is shown
   *  read-only — moving a file is not a tag edit — and cover art is replaced
   *  from a chosen image or removed; removing falls back to a `cover.jpg`
   *  beside the track, exactly as a rescan would resolve it.
   *
   *  The main title in the player strips the track number for display (see
   *  `display-title.ts`); this dialog edits the stored title, number and all. */

  import { t, tn } from '../i18n/index.svelte';
  import { tick, untrack } from 'svelte';
  import Icon from '../icons/Icon.svelte';
  import Artwork from '../Artwork.svelte';
  import ConfirmDialog from '../ConfirmDialog.svelte';
  import LyricsTab from './LyricsTab.svelte';
  import { ipc, IpcUnavailableError } from '../ipc';
  import type { TrackTagInfo } from '../ipc';
  import { SOURCES, sourceOf } from '../sources';

  interface Props {
    /** Absolute path of the file to view and edit, frozen by the caller at
     *  open. This dialog never re-reads it reactively: it mounts per opening
     *  and unmounts on close, so a new opening is a new component. */
    path: string;
    onClose: () => void;
    /** Called with the saved tags before the dialog closes, so the caller
     *  can refresh whatever it is showing (the library row, a toast). */
    onSaved?: (info: TrackTagInfo) => void;
    /** Current playback position in seconds, for the Lyrics tab’s “now”
     *  stamp. A callback, not a value: reading it on click keeps the live
     *  position (which changes every engine tick) out of this dialog’s
     *  props — see the frozen-path contract above. */
    getPosition?: () => number;
    /** Called when an auto art search has already written a confident match
     *  to this file (and its album), so the caller can refresh the library
     *  row and the queue rows it is painting from. */
    onArtworkApplied?: (artworkId: string) => void;
  }

  let { path, onClose, onSaved, getPosition, onArtworkApplied }: Props = $props();

  /** Which tab is showing. The lyrics tab component stays mounted once
   *  visited (hidden with the `hidden` attribute), so loading it — and any
   *  unsaved edits in it — survives flipping back to the tags. */
  let tab = $state<'tags' | 'lyrics'>('tags');
  let lyricsVisited = $state(false);

  function showLyrics() {
    tab = 'lyrics';
    lyricsVisited = true;
  }

  /** Set for a streamed track, which has a page at its source and no file. */
  const source = $derived(sourceOf(path));
  const fileName = $derived(
    source ? t('info.from', { source: t(SOURCES[source].name) }) : (path.split(/[\\/]/).at(-1) ?? path)
  );

  let pageError = $state(false);

  function openPage() {
    pageError = false;
    ipc.streamOpenPage(path).catch(() => (pageError = true));
  }

  let info = $state<TrackTagInfo | null>(null);
  let loading = $state(true);
  let loadError = $state<string | null>(null);
  let busy = $state(false);
  let error = $state<string | null>(null);

  // The form. Text fields are whole values (empty clears the tag); the
  // numeric ones stay strings while editing so a cleared field is empty
  // rather than 0, and become null on save.
  let title = $state('');
  let artist = $state('');
  let album = $state('');
  let albumArtist = $state('');
  let genre = $state('');
  let composer = $state('');
  let comment = $state('');
  let year = $state('');
  let trackNo = $state('');
  let discNo = $state('');

  type ArtAction = 'keep' | 'replace' | 'remove';
  let artAction = $state<ArtAction>('keep');
  let chosenArt = $state<string | null>(null);
  /** Thumbnail key for the just-picked image, cached at pick time by
   *  `library_preview_artwork` so the preview pane shows the chosen picture
   *  immediately — before any save. Content-addressed, so the save reuses it. */
  let previewArtworkId = $state<string | null>(null);
  let artPreviewing = $state(false);
  /** Auto-search state: the cached preview key staged for Save, whether that
   *  art is already written to the album (so re-saving with it is a no-op
   *  embed, not a pending change), the in-flight flag, and the outcome line
   *  shown under the art name. */
  let stagedArtworkKey = $state<string | null>(null);
  let artAlreadyApplied = $state(false);
  let autoSearching = $state(false);
  let autoNote = $state<string | null>(null);

  /** Unsaved-edits warning state: whether the Lyrics tab reports edits of
   *  its own (it owns the lyrics rows; this dialog only hears the verdict),
   *  and whether the discard prompt is currently up. */
  let lyricsDirty = $state(false);
  let discardPromptOpen = $state(false);

  function setLyricsDirty(dirty: boolean) {
    lyricsDirty = dirty;
  }

  let firstField = $state<HTMLInputElement | undefined>(undefined);

  /** Where focus goes back when the dialog closes: whoever opened it. Captured
   *  once, plain, at mount — the click that opened the dialog focused its
   *  button before this component existed. */
  const opener =
    document.activeElement instanceof HTMLElement ? document.activeElement : null;

  // Restore focus on unmount only. An effect with no reactive reads runs
  // once, so nothing here can re-run — and hand focus back and forth —
  // while the dialog stands open.
  $effect(() => {
    return () => {
      if (opener?.isConnected) opener.focus();
    };
  });

  // Load once, for the path handed in at open. The read is untracked on
  // purpose: this dialog is mounted per opening with its path already frozen
  // by the caller, and an effect that re-ran on any later prop churn would
  // reload the tags — and reset the fields — under the user mid-edit. The
  // first field is focused from the load itself (`tick` after the form
  // renders), not from a reactive effect watching the input’s binding, for
  // the same reason: bindings settle after mounts and unmounts, and an
  // effect keyed to one keeps re-firing its cleanup (focus the opener) each
  // time.
  $effect(() => {
    const openedPath = untrack(() => path);
    let current = true;
    ipc
      .trackTags(openedPath)
      .then((tags) => {
        if (!current) return;
        info = tags;
        title = tags.title;
        artist = tags.artist;
        album = tags.album;
        albumArtist = tags.album_artist;
        genre = tags.genre;
        composer = tags.composer;
        comment = tags.comment;
        year = tags.year === null ? '' : String(tags.year);
        trackNo = tags.track_no === null ? '' : String(tags.track_no);
        discNo = tags.disc_no === null ? '' : String(tags.disc_no);
        void tick().then(() => {
          if (current) firstField?.focus();
        });
      })
      .catch((e) => {
        if (!current) return;
        loadError =
          e instanceof IpcUnavailableError
            ? t('info.needsApp')
            : String(e);
      })
      .finally(() => {
        if (current) loading = false;
      });
    return () => {
      current = false;
    };
  });

  function portal(node: HTMLElement) {
    document.body.appendChild(node);
    return () => node.remove();
  }

  const shownArtworkId = $derived(
    artAction === 'remove'
      ? null
      : artAction === 'replace' && previewArtworkId
        ? previewArtworkId
        : (info?.artwork_id ?? null)
  );
  const chosenName = $derived(
    artAction === 'replace' && chosenArt ? (chosenArt.split(/[\\/]/).at(-1) ?? chosenArt) : null
  );

  /** Pick a cover image and preview it in place: the backend caches its
   *  thumbnail and returns the key, so the preview pane swaps to the chosen
   *  picture right away and an unusable image fails here, at pick time,
   *  rather than at save. */
  async function chooseArt() {
    if (busy || artPreviewing) return;
    error = null;
    artPreviewing = true;
    try {
      const picked = await ipc.pickImageFile(info?.directory ?? null);
      if (!picked) return;
      const key = await ipc.previewArtworkImage(picked);
      chosenArt = picked;
      previewArtworkId = key;
      stagedArtworkKey = null;
      artAlreadyApplied = false;
      autoNote = null;
      artAction = 'replace';
    } catch (e) {
      error =
        e instanceof IpcUnavailableError
          ? t('info.pickerNeedsApp')
          : String(e);
    } finally {
      artPreviewing = false;
    }
  }

  /** Search cover art online for this song. A confident match has already
   *  been written to every track of the album by the backend — the preview
   *  shows it, `artAlreadyApplied` keeps it out of the unsaved-changes
   *  warning, and the caller refreshes what it paints from. A weak match
   *  writes nothing and only stages the preview (embedded on Save via its
   *  cache key), because overwriting a whole album on a guess is not a
   *  kindness. */
  async function autoSearchArt() {
    if (busy || artPreviewing || autoSearching) return;
    autoSearching = true;
    error = null;
    try {
      const out = await ipc.autoArtwork(path);
      previewArtworkId = out.artwork_id;
      chosenArt = null;
      stagedArtworkKey = out.artwork_id;
      artAction = 'replace';
      const written = out.applied + out.deferred;
      if (out.confident && written > 0) {
        artAlreadyApplied = true;
        if (info) info.artwork_id = out.artwork_id;
        const notes = [
          tn('info.artApplied', out.album_tracks, {
            candidate: out.candidate,
            source: out.source,
            written
          })
        ];
        if (out.deferred > 0) notes.push(t('info.artDeferred', { count: out.deferred }));
        if (out.failed > 0) notes.push(t('info.artFailed', { count: out.failed }));
        autoNote = notes.join(' · ');
        onArtworkApplied?.(out.artwork_id);
      } else {
        artAlreadyApplied = false;
        autoNote = out.confident
          ? t('info.artWriteFailed', { candidate: out.candidate, source: out.source })
          : t('info.artLowConfidence', { candidate: out.candidate, source: out.source });
      }
    } catch (e) {
      error =
        e instanceof IpcUnavailableError
          ? t('info.artNeedsApp')
          : String(e);
    } finally {
      autoSearching = false;
    }
  }

  function numberOrNull(text: string): number | null {
    const trimmed = text.trim();
    if (!trimmed) return null;
    const value = Number(trimmed);
    return Number.isFinite(value) ? Math.trunc(value) : null;
  }

  /** Whether the tags form differs from what was loaded — the same fields
   *  `save` sends, compared as values (numbers parsed, so retyping `1989`
   *  over `1989` is not a change). Cover-art intent counts: choosing a
   *  replacement or marking removal is an edit until saved or undone. */
  const tagsDirty = $derived(
    info !== null &&
      (title !== info.title ||
        artist !== info.artist ||
        album !== info.album ||
        albumArtist !== info.album_artist ||
        genre !== info.genre ||
        composer !== info.composer ||
        comment !== info.comment ||
        numberOrNull(year) !== info.year ||
        numberOrNull(trackNo) !== info.track_no ||
        numberOrNull(discNo) !== info.disc_no ||
        artAction === 'remove' ||
        (artAction === 'replace' && !artAlreadyApplied))
  );

  /** The one way out of this dialog besides saving: close, but warn first
   *  when either tab holds unsaved edits. Every close affordance (✕,
   *  Cancel, Escape, scrim click) goes through here so none of them can
   *  lose work silently; a successful save calls `onClose` directly,
   *  having just persisted everything the warning would have named. */
  function requestClose() {
    if (busy || artPreviewing || autoSearching) return;
    if (tagsDirty || lyricsDirty) {
      // Idempotent: a repeat close attempt while the prompt is already up
      // just re-asserts it, never falls through to a silent close.
      discardPromptOpen = true;
      return;
    }
    onClose();
  }

  async function save() {
    if (busy || !info) return;
    busy = true;
    error = null;
    try {
      const saved = await ipc.updateTags(path, {
        title,
        artist,
        album,
        album_artist: albumArtist,
        genre,
        composer,
        comment,
        year: numberOrNull(year),
        track_no: numberOrNull(trackNo),
        disc_no: numberOrNull(discNo),
        art_action: artAction,
        art_path: artAction === 'replace' ? chosenArt : null,
        art_key: artAction === 'replace' ? stagedArtworkKey : null
      });
      onSaved?.(saved);
      onClose();
    } catch (e) {
      error =
        e instanceof IpcUnavailableError
          ? t('info.saveNeedsApp')
          : String(e);
    } finally {
      busy = false;
    }
  }

  function onKeyDown(event: KeyboardEvent) {
    if (event.key === 'Escape') {
      event.preventDefault();
      event.stopPropagation();
      if (!busy) requestClose();
      return;
    }
    if (event.key !== 'Tab') return;
    // Keep Tab inside the card: it is a modal over the player, which keeps
    // answering its own keys (arrows, Escape) behind it.
    const card = event.currentTarget as HTMLElement;
    // Visible only: the hidden tab’s controls are still in the DOM (that is
    // what keeps its state), and Tab must not land in a display:none field.
    const focusables = [
      ...card.querySelectorAll<HTMLElement>(
        'input:not([disabled]), textarea:not([disabled]), button:not([disabled])'
      )
    ].filter((el) => el.getClientRects().length > 0);
    if (focusables.length === 0) return;
    const first = focusables[0];
    const last = focusables.at(-1);
    if (!first || !last) return;
    if (event.shiftKey && document.activeElement === first) {
      event.preventDefault();
      last.focus();
    } else if (!event.shiftKey && document.activeElement === last) {
      event.preventDefault();
      first.focus();
    }
  }
</script>

<div
  class="overlay"
  {@attach portal}
  role="presentation"
  onclick={(event) => {
    if (event.target === event.currentTarget && !busy) requestClose();
  }}
  onkeydown={onKeyDown}
>
  <div
    class="card"
    role="dialog"
    aria-modal="true"
    aria-labelledby="track-info-title"
    aria-describedby="track-info-sub"
  >
    <div class="head">
      <div class="head-text">
        <h2 id="track-info-title">{t('info.title')}</h2>
        <p id="track-info-sub" class="sub truncate" title={path}>{fileName}</p>
      </div>
      <button
        class="icon-btn"
        aria-label={t('common.close')}
        disabled={busy}
        onclick={requestClose}
      >
        <Icon name="close" size={18} />
      </button>
    </div>

    <div class="tabs" role="tablist" aria-label={t('info.sections')}>
      <button
        type="button"
        role="tab"
        class="tab-btn"
        class:active={tab === 'tags'}
        aria-selected={tab === 'tags'}
        onclick={() => (tab = 'tags')}
      >
        {t('info.tags')}
      </button>
      <button
        type="button"
        role="tab"
        class="tab-btn"
        class:active={tab === 'lyrics'}
        aria-selected={tab === 'lyrics'}
        onclick={showLyrics}
      >
        {t('nav.lyrics')}
      </button>
    </div>

    {#if tab === 'tags'}
    {#if loading}
      <p class="note">{t('info.reading')}</p>
    {:else if loadError}
      <p class={source ? 'note' : 'error'} role="alert">{loadError}</p>
      {#if source}
        <div class="actions">
          <button type="button" class="act" onclick={openPage}>{t(SOURCES[source].open)}</button>
        </div>
        {#if pageError}<p class="error" role="alert">{t('common.browserFailed')}</p>{/if}
      {/if}
    {:else}
      <form
        class="form"
        onsubmit={(event) => {
          event.preventDefault();
          void save();
        }}
      >
        <div class="art-row">
          <div class="art">
            <Artwork artworkId={shownArtworkId} size={72} radius="var(--r-md)" />
          </div>
          <div class="art-actions">
            <span class="art-label">{t('info.art')}</span>
            {#if chosenName}
              <span class="art-name truncate" title={chosenArt ?? ''}>{t('info.previewing', { name: chosenName })}</span>
            {:else if artPreviewing}
              <span class="art-name">{t('info.preparingPreview')}</span>
            {:else if artAction === 'remove'}
              <span class="art-name">{t('info.willRemove')}</span>
            {:else if info?.has_art}
              <span class="art-name">{t('info.embedded')}</span>
            {:else}
              <span class="art-name">{t('info.noneEmbedded')}</span>
            {/if}
            {#if autoNote}
              <span class="art-name">{autoNote}</span>
            {/if}
            <div class="art-buttons">
              <button
                type="button"
                class="act"
                disabled={busy || artPreviewing || autoSearching}
                onclick={() => void chooseArt()}
              >
                {artPreviewing ? t('info.preparing') : t('info.chooseImage')}
              </button>
              <button
                type="button"
                class="act"
                disabled={busy || artPreviewing || autoSearching}
                title={t('info.autoSearchHint')}
                onclick={() => void autoSearchArt()}
              >
                {autoSearching ? t('common.searching') : t('info.autoSearch')}
              </button>
              {#if artAction !== 'keep'}
                <button
                  type="button"
                  class="act"
                  disabled={busy || artPreviewing || autoSearching}
                  onclick={() => {
                    artAction = 'keep';
                    artAlreadyApplied = false;
                    stagedArtworkKey = null;
                  }}
                >
                  {t('info.keepOriginal')}
                </button>
              {:else}
                <button
                  type="button"
                  class="act"
                  disabled={busy || artPreviewing || autoSearching || !info?.has_art}
                  onclick={() => (artAction = 'remove')}
                >
                  {t('info.removeArt')}
                </button>
              {/if}
            </div>
          </div>
        </div>

        <div class="fields">
          <label class="field">
            <span>{t('field.title')}</span>
            <input bind:this={firstField} bind:value={title} disabled={busy} maxlength="512" />
          </label>
          <label class="field">
            <span>{t('field.artist')}</span>
            <input bind:value={artist} disabled={busy} maxlength="512" />
          </label>
          <label class="field">
            <span>{t('field.album')}</span>
            <input bind:value={album} disabled={busy} maxlength="512" />
          </label>
          <label class="field">
            <span>{t('field.albumArtist')}</span>
            <input bind:value={albumArtist} disabled={busy} maxlength="512" />
          </label>
          <label class="field">
            <span>{t('field.composer')}</span>
            <input bind:value={composer} disabled={busy} maxlength="512" />
          </label>
          <label class="field">
            <span>{t('field.genre')}</span>
            <input bind:value={genre} disabled={busy} maxlength="512" />
          </label>
          <div class="numbers">
            <label class="field">
              <span>{t('field.year')}</span>
              <input
                bind:value={year}
                disabled={busy}
                type="number"
                inputmode="numeric"
                min="1000"
                max="2999"
                placeholder="—"
              />
            </label>
            <label class="field">
              <span>{t('field.trackNumber')}</span>
              <input
                bind:value={trackNo}
                disabled={busy}
                type="number"
                inputmode="numeric"
                min="0"
                placeholder="—"
              />
            </label>
            <label class="field">
              <span>{t('field.discNumber')}</span>
              <input
                bind:value={discNo}
                disabled={busy}
                type="number"
                inputmode="numeric"
                min="0"
                placeholder="—"
              />
            </label>
          </div>
          <label class="field">
            <span>{t('field.comment')}</span>
            <textarea bind:value={comment} disabled={busy} rows="2" maxlength="512"></textarea>
          </label>
          <label class="field">
            <span>{t('field.directory')}</span>
            <input
              value={info?.directory ?? ''}
              readonly
              title={info?.directory ?? ''}
              aria-describedby="directory-note"
            />
          </label>
          <p id="directory-note" class="note">
            {t('info.directoryNote')}
          </p>
        </div>

        {#if error}
          <p class="error" role="alert">{error}</p>
        {/if}

        <div class="actions">
          <button type="button" class="act" disabled={busy} onclick={requestClose}>
            {t('common.cancel')}
          </button>
          <button type="submit" class="act primary" disabled={busy}>
            {busy ? t('common.saving') : t('common.save')}
          </button>
        </div>
      </form>
    {/if}
    {/if}

    {#if lyricsVisited}
      <div class="lyrics-slot" hidden={tab !== 'lyrics'}>
        <LyricsTab {path} {getPosition} onDirtyChange={setLyricsDirty} />
      </div>
    {/if}
  </div>

  {#if discardPromptOpen}
    <ConfirmDialog
      title={t('info.discardAsk')}
      message={t(lyricsDirty ? 'info.discardBoth' : 'info.discardTags')}
      confirmLabel={t('info.discard')}
      cancelLabel={t('info.keepEditing')}
      onConfirm={() => {
        discardPromptOpen = false;
        onClose();
      }}
      onCancel={() => (discardPromptOpen = false)}
    />
  {/if}
</div>

<style>
  .overlay {
    position: fixed;
    inset: 0;
    z-index: calc(var(--z-popup) + 10);
    display: grid;
    place-items: center;
    padding: 24px;
    background: rgb(0 0 0 / 0.46);
    animation: fade var(--t-fast) var(--ease-out);
  }

  .card {
    width: min(520px, 100%);
    max-height: calc(100vh - 48px);
    overflow-y: auto;
    padding: 18px;
    border: 1px solid var(--border);
    border-radius: var(--r-lg);
    background: var(--bg-elevated);
    box-shadow: var(--shadow-3);
    color: var(--text);
    animation: rise var(--t-fast) var(--ease-out);
  }

  .head {
    display: flex;
    align-items: flex-start;
    gap: 12px;
  }

  .head-text {
    flex: 1;
    min-width: 0;
  }

  h2 {
    margin: 0;
    font-family: var(--font-display);
    font-size: 16px;
  }

  .sub {
    margin: 2px 0 0;
    font-size: 12px;
    color: var(--text-muted);
  }

  .icon-btn {
    display: grid;
    place-items: center;
    width: var(--ctl-size);
    height: var(--ctl-size);
    flex: none;
    border-radius: var(--ctl-radius);
    color: var(--text-muted);
    transition:
      background var(--t-fast) var(--ease-out),
      color var(--t-fast) var(--ease-out);
  }

  .icon-btn:hover:not(:disabled) {
    background: var(--bg-hover);
    color: var(--text);
  }

  .icon-btn:disabled {
    opacity: 0.5;
  }

  .tabs {
    display: flex;
    gap: 2px;
    margin-top: 14px;
    padding: 2px;
    border: 1px solid var(--border);
    border-radius: var(--r-md);
    background: var(--bg-surface);
  }

  .tab-btn {
    flex: 1;
    padding: 6px 12px;
    border-radius: var(--r-sm);
    font-size: 12.5px;
    color: var(--text-muted);
    transition:
      background var(--t-fast) var(--ease-out),
      color var(--t-fast) var(--ease-out);
  }

  .tab-btn:hover:not(:disabled) {
    color: var(--text);
  }

  .tab-btn.active {
    background: var(--bg-hover);
    color: var(--text);
    font-weight: 600;
  }

  .tab-btn:disabled {
    opacity: 0.5;
  }

  /* The UA stylesheet hides [hidden] already; stated so a later display
     rule on this class can never quietly un-hide the inactive tab. */
  .lyrics-slot[hidden] {
    display: none;
  }

  .form {
    display: flex;
    flex-direction: column;
    gap: 14px;
    margin-top: 14px;
  }

  .art-row {
    display: flex;
    gap: 14px;
    align-items: center;
  }

  .art {
    flex: none;
    border-radius: var(--r-md);
    overflow: hidden;
    background: var(--bg-surface);
    box-shadow: var(--shadow-1);
    line-height: 0;
  }

  .art-actions {
    display: flex;
    flex-direction: column;
    gap: 6px;
    min-width: 0;
  }

  .art-label {
    font-size: 11px;
    font-weight: 600;
    letter-spacing: 0.04em;
    text-transform: uppercase;
    color: var(--text-faint);
  }

  .art-name {
    font-size: 12.5px;
    color: var(--text-muted);
  }

  .art-buttons {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
  }

  .fields {
    display: flex;
    flex-direction: column;
    gap: 10px;
  }

  .numbers {
    display: grid;
    grid-template-columns: repeat(3, 1fr);
    gap: 10px;
  }

  .field {
    display: flex;
    flex-direction: column;
    gap: 4px;
    min-width: 0;
  }

  .field span {
    font-size: 11px;
    font-weight: 600;
    letter-spacing: 0.04em;
    text-transform: uppercase;
    color: var(--text-faint);
  }

  .field input,
  .field textarea {
    width: 100%;
    min-width: 0;
    padding: 7px 10px;
    border: 1px solid var(--border);
    border-radius: var(--r-md);
    background: var(--bg-surface);
    color: var(--text);
    font-size: 13px;
    transition:
      border-color var(--t-fast) var(--ease-out),
      background var(--t-fast) var(--ease-out);
  }

  .field textarea {
    resize: vertical;
  }

  .field input:hover:not(:disabled),
  .field textarea:hover:not(:disabled) {
    background: var(--bg-hover);
  }

  .field input:focus,
  .field textarea:focus {
    border-color: var(--accent-soft);
    outline: none;
  }

  .field input:disabled,
  .field textarea:disabled {
    opacity: 0.55;
  }

  .field input[readonly] {
    color: var(--text-muted);
  }

  .note {
    margin: 0;
    font-size: 12px;
    line-height: 1.5;
    color: var(--text-muted);
  }

  .error {
    margin: 0;
    padding: 8px 10px;
    border-radius: var(--r-sm);
    background: color-mix(in oklab, var(--danger) 14%, transparent);
    color: var(--danger);
    font-size: 12px;
  }

  .actions {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
  }

  .act {
    height: var(--ctl-size);
    padding-inline: 14px;
    border: 1px solid var(--border);
    border-radius: var(--r-md);
    background: var(--bg-surface);
    color: var(--text);
    font-size: 12.5px;
    transition:
      background var(--t-fast) var(--ease-out),
      color var(--t-fast) var(--ease-out);
  }

  .act:hover:not(:disabled) {
    background: var(--bg-hover);
  }

  .act:disabled {
    opacity: 0.5;
  }

  .act.primary {
    border-color: var(--accent-soft);
    background: var(--accent-soft);
    color: var(--accent);
    font-weight: 600;
  }

  .act.primary:hover:not(:disabled) {
    background: var(--accent-soft);
    color: var(--text);
  }

  @keyframes fade {
    from {
      opacity: 0;
    }
  }

  @keyframes rise {
    from {
      opacity: 0;
      transform: translateY(6px) scale(0.98);
    }
  }
</style>
