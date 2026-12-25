<script lang="ts">
  /** Edit the tags an album carries as one record — from the Albums grid's
   *  right-click menu.
   *
   *  An album is not a file: its tags live on every track that belongs to it,
   *  so saving writes the shared fields (album title, album artist, genre,
   *  year) to each one through the same per-file `library_update_tags` the
   *  song editor uses. Per-track fields — title, artist, track and disc
   *  numbers, composer, comment — are not sent, so editing an album cannot
   *  flatten a compilation's featured performers or renumber its discs.
   *
   *  A shared field the user did not touch is not sent either:
   *  where the tracks disagree (a remaster's stray year, one track with no
   *  genre) the field opens blank-with-a-hint and saving leaves each track's
   *  own value alone. Only a field changed from what the dialog opened with
   *  is applied to all of them — that is what "set it on the album" means,
   *  and typing over the varied placeholder is exactly that change.
   *
   *  Cover art works as in the song editor, once for the whole album: a
   *  picked image (or a staged auto-search preview) is embedded into every
   *  track on save, and removal strips every track's embedded picture. A
   *  confident auto-search match is the backend's to apply immediately —
   *  it writes the whole album itself — so here it is only shown, reported,
   *  and refreshed through `onSaved`, exactly as in `TrackInfoDialog`. */

  import { tick, untrack } from 'svelte';
  import { t, tn } from '../i18n/index.svelte';
  import Icon from '../icons/Icon.svelte';
  import Artwork from '../Artwork.svelte';
  import ConfirmDialog from '../ConfirmDialog.svelte';
  import { ipc, IpcUnavailableError } from '../ipc';
  import type { Album, LibraryTrack } from '../ipc';
  import { changedFields, numberOrNull, type NumberField } from '../tag-form';

  /** Same cap the detail screen's track list uses: an album with more tracks
   *  than this would be retagged only in part, and say so nowhere. */
  const TRACK_CAP = 2000;

  interface Props {
    /** The album row that was right-clicked, frozen by the caller at open. */
    album: Album;
    onClose: () => void;
    /** Paths actually rewritten, handed over before the dialog closes (and
     *  after a partial save too) so the caller can refresh the rows and the
     *  album list behind it. */
    onSaved?: (paths: string[]) => void;
  }

  let { album, onClose, onSaved }: Props = $props();

  const subtitle = $derived(
    [album.artist, tn('count.tracks', album.track_count)].filter(Boolean).join(' · ')
  );

  let tracks = $state<LibraryTrack[]>([]);
  let loading = $state(true);
  let loadError = $state<string | null>(null);
  let busy = $state(false);
  let error = $state<string | null>(null);
  let discardPromptOpen = $state(false);

  // The form. Year is read through `numberOrNull`, as in the song editor.
  let albumTitle = $state('');
  let albumArtist = $state('');
  let genre = $state('');
  let year = $state<NumberField>(null);
  /** Whether the tracks disagreed on a field, so its blank is “varies” rather
   *  than “unset” — the difference between leaving it alone and clearing it. */
  let genreVaried = $state(false);
  let yearVaried = $state(false);

  /** The values the fields opened with. A field counts as an album edit only
   *  when it differs from these — see the note at the top. */
  let initial = $state<{
    album: string;
    album_artist: string;
    genre: string;
    year: number | null;
  }>({ album: '', album_artist: '', genre: '', year: null });

  // Cover art, as in `TrackInfoDialog`: intent is staged here and written to
  // every track on save, except a confident auto-search match, which the
  // backend has already written album-wide.
  type ArtAction = 'keep' | 'replace' | 'remove';
  let artAction = $state<ArtAction>('keep');
  let chosenArt = $state<string | null>(null);
  let previewArtworkId = $state<string | null>(null);
  let stagedArtworkKey = $state<string | null>(null);
  let artPreviewing = $state(false);
  let autoSearching = $state(false);
  let autoNote = $state<string | null>(null);
  /** The cover the album currently carries, updated in place when a confident
   *  auto-search lands so the header preview stops showing the old tile. */
  let currentArtworkId = $state<string | null>(untrack(() => album.artwork_id));
  /** Whether that cover is embedded, going by the album's first file; false for
   *  a picture in the folder, null until the file has been read. */
  let coverEmbedded = $state<boolean | null>(null);

  const shownArtworkId = $derived(
    artAction === 'remove'
      ? null
      : artAction === 'replace' && previewArtworkId
        ? previewArtworkId
        : currentArtworkId
  );
  const chosenName = $derived(
    artAction === 'replace' && chosenArt ? (chosenArt.split(/[\\/]/).at(-1) ?? chosenArt) : null
  );

  let firstField = $state<HTMLInputElement | undefined>(undefined);

  // Focus returns to the tile that opened the menu when the dialog closes,
  // as in `TrackInfoDialog`.
  const opener =
    document.activeElement instanceof HTMLElement ? document.activeElement : null;
  $effect(() => {
    return () => {
      if (opener?.isConnected) opener.focus();
    };
  });

  // Load once, for the album handed in at open — untracked for the same
  // reason as the song editor: this dialog mounts per opening, and a reload
  // on prop churn would reset the fields under the user mid-edit.
  $effect(() => {
    const opened = untrack(() => album);
    let current = true;
    ipc
      .albumTracks(opened.album, opened.artist, TRACK_CAP)
      .then((rows) => {
        if (!current) return;
        if (rows.length === 0) {
          loadError = t('albumTags.noTracks');
          return;
        }
        tracks = rows;
        const oneGenre = rows.every((row) => row.genre === rows[0]?.genre);
        const oneYear = rows.every((row) => row.year === rows[0]?.year);
        genreVaried = !oneGenre;
        yearVaried = !oneYear;
        albumTitle = opened.album;
        // The effective album artist — what the grid grouped by. Shown even
        // where each track's own album_artist tag is empty; it is written
        // back only if the user actually changes it.
        albumArtist = opened.artist;
        genre = oneGenre ? (rows[0]?.genre ?? '') : '';
        const sharedYear = oneYear ? (rows[0]?.year ?? null) : null;
        year = sharedYear;
        initial = { album: albumTitle, album_artist: albumArtist, genre, year: sharedYear };
        const first = rows[0];
        if (first && currentArtworkId !== null) {
          // Only for the line that says where the cover is; without an answer
          // it is left out.
          ipc
            .trackTags(first.path)
            .then((tags) => {
              if (current) coverEmbedded ??= tags.has_art;
            })
            .catch((e) => console.warn('library_track_tags failed', e));
        }
        void tick().then(() => {
          if (current) firstField?.focus();
        });
      })
      .catch((e) => {
        if (!current) return;
        loadError =
          e instanceof IpcUnavailableError ? t('info.needsApp') : String(e);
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

  /** Pick a cover image and preview it in the header: the backend caches its
   *  thumbnail and returns the key, so the preview swaps right away and an
   *  unusable image fails here, at pick time, rather than at save. */
  async function chooseArt() {
    const first = tracks[0];
    if (busy || artPreviewing || autoSearching || !first) return;
    error = null;
    artPreviewing = true;
    try {
      const directory = first.path.replace(/[\\/][^\\/]*$/, '');
      const picked = await ipc.pickImageFile(directory || null);
      if (!picked) return;
      const key = await ipc.previewArtworkImage(picked);
      chosenArt = picked;
      previewArtworkId = key;
      stagedArtworkKey = null;
      autoNote = null;
      artAction = 'replace';
    } catch (e) {
      error =
        e instanceof IpcUnavailableError ? t('info.pickerNeedsApp') : String(e);
    } finally {
      artPreviewing = false;
    }
  }

  /** Search cover art online for this album, through its first track. A
   *  confident match has already been written to every track by the backend
   *  (searched and scored on that track's tags as they stand in the library,
   *  before any unsaved text edits here), so it is shown as the album's cover
   *  and `onSaved` refreshes the rows and grid behind the dialog. Where a
   *  track could not be written it stays staged, for Save to try again and say
   *  why. A weak match
   *  writes nothing and only stages the preview, embedded into every track
   *  on Save via its cache key. */
  async function autoSearchArt() {
    const first = tracks[0];
    if (busy || artPreviewing || autoSearching || !first) return;
    autoSearching = true;
    error = null;
    try {
      const out = await ipc.autoArtwork(first.path);
      chosenArt = null;
      if (out.paths.length > 0) {
        currentArtworkId = out.artwork_id;
        coverEmbedded = true;
        const notes = [
          tn('info.artApplied', out.album_tracks, {
            candidate: out.candidate,
            source: out.source,
            written: out.paths.length
          })
        ];
        if (out.deferred > 0) notes.push(t('info.artDeferred', { count: out.deferred }));
        if (out.failed > 0) notes.push(t('info.artFailed', { count: out.failed }));
        autoNote = notes.join(' · ');
        onSaved?.(out.paths);
      } else {
        autoNote = out.confident
          ? t('albumTags.artWriteFailed', { candidate: out.candidate, source: out.source })
          : t('albumTags.artLowConfidence', { candidate: out.candidate, source: out.source });
      }
      if (out.paths.length > 0 && out.failed === 0) {
        artAction = 'keep';
      } else {
        previewArtworkId = out.artwork_id;
        stagedArtworkKey = out.artwork_id;
        artAction = 'replace';
      }
    } catch (e) {
      error = e instanceof IpcUnavailableError ? t('info.artNeedsApp') : String(e);
    } finally {
      autoSearching = false;
    }
  }

  /** The shared fields the user actually changed. */
  const edits = $derived(
    changedFields<typeof initial>(initial, {
      album: albumTitle,
      album_artist: albumArtist,
      genre,
      year: numberOrNull(year)
    })
  );
  const dirty = $derived(Object.keys(edits).length > 0 || artAction !== 'keep');

  function requestClose() {
    if (busy || artPreviewing || autoSearching) return;
    if (dirty) {
      discardPromptOpen = true;
      return;
    }
    onClose();
  }

  async function save() {
    if (busy || tracks.length === 0) return;
    busy = true;
    error = null;
    // Decided once: a retry after a partial save sends the same again, so the
    // tracks that already took the edit are rewritten with the same values —
    // harmless, and simpler than remembering which file failed.
    const changes = {
      ...edits,
      art_action: artAction,
      art_path: artAction === 'replace' ? chosenArt : null,
      art_key: artAction === 'replace' ? stagedArtworkKey : null
    };
    const saved: string[] = [];
    let failed = 0;
    let reason = '';
    try {
      for (const track of tracks) {
        try {
          const done = await ipc.updateTags(track.path, changes);
          saved.push(done.path);
        } catch (e) {
          if (e instanceof IpcUnavailableError) {
            error = t('info.saveNeedsApp');
            break;
          }
          failed += 1;
          reason ||= String(e);
        }
      }
    } finally {
      busy = false;
    }
    if (saved.length > 0) onSaved?.(saved);
    if (error !== null) return;
    if (failed > 0) {
      error = t('albumTags.failedSome', { failed, total: tracks.length, reason });
      return;
    }
    onClose();
  }

  function onKeyDown(event: KeyboardEvent) {
    if (event.key === 'Escape') {
      event.preventDefault();
      event.stopPropagation();
      if (!busy) requestClose();
      return;
    }
    if (event.key !== 'Tab') return;
    const card = event.currentTarget as HTMLElement;
    const focusables = [
      ...card.querySelectorAll<HTMLElement>('input:not([disabled]), button:not([disabled])')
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
    aria-labelledby="album-tags-title"
    aria-describedby="album-tags-sub"
  >
    <div class="head">
      <div class="cover">
        <Artwork artworkId={shownArtworkId} size={52} radius="var(--r-md)" />
      </div>
      <div class="head-text">
        <h2 id="album-tags-title">{t('albumTags.title')}</h2>
        <p id="album-tags-sub" class="sub truncate" title={subtitle}>{subtitle}</p>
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

    <p class="note">{t('albumTags.note')}</p>

    {#if loading}
      <p class="note">{t('info.reading')}</p>
    {:else if loadError}
      <p class="error" role="alert">{loadError}</p>
    {:else}
      <form
        class="form"
        onsubmit={(event) => {
          event.preventDefault();
          void save();
        }}
      >
        <div class="art-actions">
          <span class="art-label">{t('info.art')}</span>
          {#if chosenName}
            <span class="art-name truncate" title={chosenArt ?? ''}>{t('info.previewing', { name: chosenName })}</span>
          {:else if artPreviewing}
            <span class="art-name">{t('info.preparingPreview')}</span>
          {:else if artAction === 'remove'}
            <span class="art-name">{t('info.willRemove')}</span>
          {:else if currentArtworkId !== null}
            {#if coverEmbedded !== null}
              <span class="art-name">
                {coverEmbedded ? t('info.embedded') : t('info.folderArt')}
              </span>
            {/if}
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
                  stagedArtworkKey = null;
                  autoNote = null;
                }}
              >
                {t('info.keepOriginal')}
              </button>
            {:else}
              <button
                type="button"
                class="act"
                disabled={busy || artPreviewing || autoSearching || currentArtworkId === null}
                onclick={() => (artAction = 'remove')}
              >
                {t('info.removeArt')}
              </button>
            {/if}
          </div>
        </div>

        <div class="fields">
          <label class="field">
            <span>{t('field.album')}</span>
            <input bind:this={firstField} bind:value={albumTitle} disabled={busy} maxlength="512" />
          </label>
          <label class="field">
            <span>{t('field.albumArtist')}</span>
            <input bind:value={albumArtist} disabled={busy} maxlength="512" />
          </label>
          <label class="field">
            <span>{t('field.genre')}</span>
            <input
              bind:value={genre}
              disabled={busy}
              maxlength="512"
              placeholder={genreVaried ? t('albumTags.varied') : undefined}
            />
          </label>
          <label class="field">
            <span>{t('field.year')}</span>
            <input
              bind:value={year}
              disabled={busy}
              type="number"
              inputmode="numeric"
              min="1000"
              max="2999"
              placeholder={yearVaried ? t('albumTags.varied') : '—'}
            />
          </label>
        </div>

        {#if error}
          <p class="error" role="alert">{error}</p>
        {/if}

        <div class="actions">
          <button type="button" class="act" disabled={busy} onclick={requestClose}>
            {t('common.cancel')}
          </button>
          <button type="submit" class="act primary" disabled={busy || !dirty}>
            {busy ? t('common.saving') : t('common.save')}
          </button>
        </div>
      </form>
    {/if}
  </div>

  {#if discardPromptOpen}
    <ConfirmDialog
      title={t('info.discardAsk')}
      message={t('albumTags.discard')}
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
    width: min(460px, 100%);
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
    align-items: center;
    gap: 12px;
  }

  .cover {
    flex: none;
    border-radius: var(--r-md);
    overflow: hidden;
    background: var(--bg-surface);
    box-shadow: var(--shadow-1);
    line-height: 0;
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

  .note {
    margin: 12px 0 0;
    font-size: 12px;
    line-height: 1.5;
    color: var(--text-muted);
  }

  .form {
    display: flex;
    flex-direction: column;
    gap: 14px;
    margin-top: 14px;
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

  .field input {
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

  .field input:hover:not(:disabled),
  .field input:focus {
    background: var(--bg-hover);
  }

  .field input:focus {
    border-color: var(--accent-soft);
    outline: none;
  }

  .field input:disabled {
    opacity: 0.55;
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
