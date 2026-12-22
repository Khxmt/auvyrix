<script lang="ts">
  /** The Lyrics tab of the song-information dialog: view and edit one file’s
   *  embedded lyrics, timestamps included.
   *
   *  Loaded as raw LRC text through `library_embedded_lyrics` (embedded tag
   *  first, then a sidecar) and split into editor rows by `lrc.ts`, which
   *  keeps metadata tags and untimed lines the playback parser drops — this
   *  tab edits the file, it does not prepare a playback view. Saving writes
   *  the text back into the embedded tag (`library_update_embedded_lyrics`),
   *  starting from sidecar text when that is all there was; while the file
   *  is playing the write defers until it unloads and the outcome says so.
   *
   *  Mounted once per dialog opening and kept mounted (hidden) across tab
   *  switches, so neither the loaded lyrics nor unsaved edits are lost by
   *  flipping to the tags tab and back. The load therefore runs once, on an
   *  untracked read of `path`, exactly like the dialog’s own tag load.
   *
   *  “Now” stamps a row with the playback position at click time, read
   *  through the `getPosition` callback rather than a live prop: a position
   *  prop would change on every engine tick and churn this subtree — the
   *  flicker the dialog’s frozen-path contract exists to prevent. */

  import { untrack } from 'svelte';
  import Icon from '../icons/Icon.svelte';
  import { ipc, IpcUnavailableError } from '../ipc';
  import {
    buildLyricsText,
    detectExportFormat,
    detectLyricsFormat,
    formatLrcTime,
    hasTimedLines,
    hasWordTags,
    parseImportedLyrics,
    parseLyricsText,
    parseLrcTime,
    sortLyricsLines,
    stripWordTags,
    type LyricsEditorLine
  } from '../lrc';

  interface Props {
    /** Absolute path of the file whose lyrics these are, frozen at open. */
    path: string;
    /** Current playback position in seconds, read on demand for the “now”
     *  stamp. Stable identity from the caller, like the dialog’s callbacks. */
    getPosition?: () => number;
    /** Reports whether this tab holds unsaved edits — changed rows, or text
     *  sitting in the paste box not yet imported — so the dialog can warn
     *  before closing over them. The verdict is computed here, where the
     *  rows live; the dialog only records it. */
    onDirtyChange?: (dirty: boolean) => void;
  }

  let { path, getPosition, onDirtyChange }: Props = $props();

  let loading = $state(true);
  let loadError = $state<string | null>(null);
  let source = $state<string | null>(null);
  let lines = $state<LyricsEditorLine[]>([]);
  let mode = $state<'view' | 'edit'>('view');
  let busy = $state(false);
  let error = $state<string | null>(null);
  let note = $state<string | null>(null);
  /** The paste box’s text: plain multiline lyrics (no timestamps needed) or
   *  timed LRC, turned into rows by `importPasted`. */
  let pasteText = $state('');

  /** The lyrics text as last loaded or saved — the baseline `lyricsDirty`
   *  compares against. Built from the parsed rows, not the raw source text,
   *  so a load that merely normalises (expanded multi-stamps, canonical
   *  times) does not read as an edit. Null until the load lands. */
  let savedLyricsText = $state<string | null>(null);

  $effect(() => {
    const openedPath = untrack(() => path);
    let current = true;
    ipc
      .embeddedLyrics(openedPath)
      .then((info) => {
        if (!current) return;
        source = info.source;
        lines = info.text ? parseLyricsText(info.text) : [];
        savedLyricsText = buildLyricsText(lines);
      })
      .catch((e) => {
        if (!current) return;
        loadError =
          e instanceof IpcUnavailableError
            ? 'Lyrics need the desktop app; they are unavailable in a browser.'
            : String(e);
      })
      .finally(() => {
        if (current) loading = false;
      });
    return () => {
      current = false;
    };
  });

  const synced = $derived(hasTimedLines(lines));
  const wordTimed = $derived(hasWordTags(lines));

  /** Unsaved lyrics edits: rows differing from the loaded/saved baseline,
   *  or text still sitting in the paste box. Reported upward on change so
   *  the dialog’s close warning can name lyrics alongside tags. */
  const lyricsDirty = $derived(
    savedLyricsText !== null &&
      (buildLyricsText(lines) !== savedLyricsText || pasteText.trim() !== '')
  );

  $effect(() => {
    const dirty = lyricsDirty;
    untrack(() => onDirtyChange?.(dirty));
  });
  /** What an export defaults to right now: `.krc` while the rows carry
   *  karaoke word timings, `.lrc` otherwise. Recomputed from the rows, so
   *  stamping or deleting word tags moves the default with them. */
  const exportFormat = $derived(detectExportFormat(lines));
  const hasLyrics = $derived(lines.some((line) => line.time !== '' || line.text !== ''));

  /** Folder and file stem of the track, for the pickers’ starting folder and
   *  the export dialog’s pre-filled name. `path` is frozen, so derivations
   *  over it never churn. */
  function splitTrackPath(p: string): { dir: string; stem: string } {
    const match = /^(.*)[\\/][^\\/]*$/.exec(p);
    const name = p.split(/[\\/]/).at(-1) ?? p;
    return { dir: match?.[1] ?? '', stem: name.replace(/\.[^.]*$/, '') };
  }
  const trackDir = $derived(splitTrackPath(path).dir);
  const trackStem = $derived(splitTrackPath(path).stem);

  function showEdit() {
    note = null;
    error = null;
    if (lines.length === 0) lines = [{ time: '', text: '' }];
    mode = 'edit';
  }

  function addLine() {
    lines = [...lines, { time: '', text: '' }];
  }

  function removeLine(index: number) {
    lines = lines.filter((_, i) => i !== index);
  }

  function stampNow(index: number) {
    if (!getPosition) return;
    const line = lines[index];
    if (line) line.time = formatLrcTime(getPosition());
  }

  /** The first row whose time field is neither empty nor a stamp, as a
   *  message — or null when every row is saveable. Shared by Save and
   *  Export, which both refuse rather than dropping a stamp silently. */
  function validateTimes(): string | null {
    for (let i = 0; i < lines.length; i += 1) {
      const line = lines[i];
      if (line && line.time.trim() !== '' && parseLrcTime(line.time) === null) {
        return `Line ${i + 1}: “${line.time.trim()}” is not a time — use mm:ss.xx, or clear it.`;
      }
    }
    return null;
  }

  /** Fold imported rows into the editor: they replace a still-blank editor
   *  (the common first-run case), otherwise they append below whatever is
   *  already there — an import never silently discards typed lines. */
  function mergeImported(imported: LyricsEditorLine[], label: string) {
    if (imported.length === 0) {
      error = `No lyric lines were found in ${label}.`;
      return;
    }
    const blank = lines.every((line) => line.time === '' && line.text.trim() === '');
    lines = blank ? imported : [...lines, ...imported];
    error = null;
    note = `Imported ${imported.length} line${imported.length === 1 ? '' : 's'} from ${label}.`;
  }

  /** Paste → rows. Plain multiline text (the case with no timed lyrics to
   *  be found anywhere) becomes untimed rows via the same parser as a file
   *  import, so timed LRC and SRT pastes work too. */
  function importPasted() {
    if (!pasteText.trim()) {
      error = 'Paste some lyrics first — one line per row, timestamps optional.';
      return;
    }
    mergeImported(parseImportedLyrics(pasteText), 'the paste');
    pasteText = '';
  }

  /** Pick a lyrics file (LRC incl. karaoke word-timed, KRC, SRT, plain text)
   *  and import its lines. The file is read by the backend, bounded and
   *  extension-checked; parsing happens here, in `lrc.ts`. */
  async function importLyricsFile() {
    if (busy) return;
    busy = true;
    error = null;
    note = null;
    try {
      const picked = await ipc.pickLyricsFile(trackDir || null);
      if (!picked) return;
      const text = await ipc.readLyricsFile(picked);
      // Content first, name second: a karaoke file saved under a `.lrc` name
      // imports as the KRC it is, and the note says which format was found.
      const detected = detectLyricsFormat(text, picked);
      mergeImported(
        parseImportedLyrics(text, picked),
        `${picked.split(/[\\/]/).at(-1) ?? picked} (${detected.toUpperCase()} detected)`
      );
    } catch (e) {
      error =
        e instanceof IpcUnavailableError
          ? 'Importing lyrics needs the desktop app.'
          : String(e);
    } finally {
      busy = false;
    }
  }

  /** Write the current lines — edits included, saved or not — to a chosen
   *  file, pre-named `<track>.<format>` beside the track. The format is
   *  auto-detected from the rows (`detectExportFormat`): word-timed lyrics
   *  default to `.krc` and are converted to KRC millisecond stamps, the
   *  rest to `.lrc`. Renaming the file in the save dialog to the other
   *  extension converts to that instead — the choice there wins over the
   *  detection, deliberately, because it is the later word. */
  async function exportLyrics() {
    if (busy) return;
    if (!hasLyrics) {
      error = 'There are no lyrics to export yet.';
      return;
    }
    const invalid = validateTimes();
    if (invalid) {
      error = invalid;
      return;
    }
    busy = true;
    error = null;
    note = null;
    try {
      const picked = await ipc.pickSaveFile(`${trackStem}.${exportFormat}`);
      if (!picked) return;
      const chosen = picked.split(/[\\/]/).at(-1)?.split('.').at(-1)?.toLowerCase() ?? '';
      const format = chosen === 'krc' || chosen === 'lrc' ? chosen : exportFormat;
      await ipc.writeLyricsFile(picked, buildLyricsText(lines, format));
      note = `Exported ${format.toUpperCase()} to ${picked.split(/[\\/]/).at(-1) ?? picked}.`;
    } catch (e) {
      error =
        e instanceof IpcUnavailableError
          ? 'Exporting lyrics needs the desktop app.'
          : String(e);
    } finally {
      busy = false;
    }
  }

  async function save() {
    if (busy) return;
    const invalid = validateTimes();
    if (invalid) {
      error = invalid;
      return;
    }
    busy = true;
    error = null;
    note = null;
    try {
      const outcome = await ipc.updateEmbeddedLyrics(path, buildLyricsText(lines));
      // The baseline moves with the save: what is now in the file (or queued
      // to land there) is the new “unchanged”, so the close warning stands
      // down for rows — paste text not yet imported still counts, rightly.
      savedLyricsText = buildLyricsText(lines);
      source = 'embedded';
      mode = 'view';
      note = outcome.deferred
        ? 'Saved — it will be written to the file when this track unloads.'
        : 'Embedded lyrics saved.';
    } catch (e) {
      error =
        e instanceof IpcUnavailableError
          ? 'Saving lyrics needs the desktop app.'
          : String(e);
    } finally {
      busy = false;
    }
  }
</script>

<div class="lyrics-tab">
  <div class="tab-head">
    <span class="source-note">
      {#if loading}
        Reading the file’s lyrics…
      {:else if source === 'embedded'}
        Embedded in the file{synced ? ' · synced' : ''}
      {:else if source === 'sidecar'}
        From the .lrc sidecar — saving embeds it in the file
      {:else}
        No lyrics in this file yet
      {/if}
    </span>
    <button
      type="button"
      class="act head-act"
      disabled={loading || busy || !hasLyrics}
      title={exportFormat === 'krc'
        ? 'Export these lyrics as .krc — karaoke word timings detected'
        : 'Export these lyrics as .lrc'}
      onclick={() => void exportLyrics()}
    >
      Export…
    </button>
    <div class="mode-toggle" role="group" aria-label="Lyrics mode">
      <button
        type="button"
        class="mode-btn"
        class:active={mode === 'view'}
        aria-pressed={mode === 'view'}
        disabled={loading || busy}
        onclick={() => (mode = 'view')}
      >
        View
      </button>
      <button
        type="button"
        class="mode-btn"
        class:active={mode === 'edit'}
        aria-pressed={mode === 'edit'}
        disabled={loading || busy}
        onclick={showEdit}
      >
        Edit
      </button>
    </div>
  </div>

  {#if loading}
    <p class="note">Reading the file’s lyrics…</p>
  {:else if loadError}
    <p class="error" role="alert">{loadError}</p>
  {:else if mode === 'view'}
    {#if !hasLyrics}
      <p class="note empty">
        No embedded lyrics in this file. Switch to Edit to write some — times like
        <code>00:12.34</code> make them follow the playback in the lyrics viewer.
      </p>
    {:else}
      <div class="viewer" aria-label="Embedded lyrics">
        {#each lines as line, i (i)}
          <p class="viewer-line" class:blank={line.time === '' && line.text === ''}>
            {#if line.time}
              <span class="stamp">[{line.time}]</span>
            {/if}{stripWordTags(line.text)}
          </p>
        {/each}
      </div>
      {#if wordTimed}
        <p class="note">
          Word-by-word karaoke timings are in this text — the editor keeps them; the viewer
          just doesn’t print them.
        </p>
      {/if}
    {/if}
  {:else}
    <div class="editor" aria-label="Edit embedded lyrics">
      {#each lines as line, i (i)}
        <div class="edit-row">
          <input
            class="time-input"
            bind:value={line.time}
            disabled={busy}
            placeholder="mm:ss.xx"
            inputmode="numeric"
            aria-label={`Time for line ${i + 1}`}
            title="Timestamp (mm:ss.xx), empty for a plain line"
          />
          <input
            class="text-input"
            bind:value={line.text}
            disabled={busy}
            placeholder="Lyric line"
            aria-label={`Text for line ${i + 1}`}
          />
          {#if getPosition}
            <button
              type="button"
              class="row-btn"
              disabled={busy}
              title="Stamp with the current playback position"
              aria-label={`Stamp line ${i + 1} with the current position`}
              onclick={() => stampNow(i)}
            >
              Now
            </button>
          {/if}
          <button
            type="button"
            class="row-btn icon-row-btn"
            disabled={busy}
            aria-label={`Delete line ${i + 1}`}
            onclick={() => removeLine(i)}
          >
            <Icon name="close" size={15} />
          </button>
        </div>
      {/each}
      <div class="edit-actions">
        <button type="button" class="act" disabled={busy} onclick={addLine}>Add line</button>
        <button
          type="button"
          class="act"
          disabled={busy || !synced}
          onclick={() => (lines = sortLyricsLines(lines))}
        >
          Sort by time
        </button>
      </div>
    </div>

    <div class="paste-box">
      <label class="paste-field">
        <span>Paste lyrics</span>
        <textarea
          bind:value={pasteText}
          disabled={busy}
          rows="4"
          placeholder="One lyric per line — timestamps optional. Plain lines work too."
        ></textarea>
      </label>
      <div class="paste-actions">
        <button
          type="button"
          class="act"
          disabled={busy || !pasteText.trim()}
          onclick={importPasted}
        >
          Add pasted lines
        </button>
        <button type="button" class="act" disabled={busy} onclick={() => void importLyricsFile()}>
          Import lyrics file…
        </button>
      </div>
      <p class="note">
        Timed LRC, karaoke (.krc / word-timed .lrc), .srt and plain text all import. Imported
        lines append below yours, and word timings are kept.
      </p>
    </div>
  {/if}

  {#if error}
    <p class="error" role="alert">{error}</p>
  {/if}
  {#if note}
    <p class="note saved" role="status">{note}</p>
  {/if}

  {#if mode === 'edit' && !loading && !loadError}
    <div class="actions">
      <button type="button" class="act" disabled={busy} onclick={() => (mode = 'view')}>
        Cancel
      </button>
      <button type="button" class="act primary" disabled={busy} onclick={() => void save()}>
        {busy ? 'Saving…' : 'Save lyrics'}
      </button>
    </div>
  {/if}
</div>

<style>
  .lyrics-tab {
    display: flex;
    flex-direction: column;
    gap: 12px;
    margin-top: 14px;
  }

  .tab-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
  }

  .source-note {
    font-size: 12px;
    color: var(--text-muted);
    min-width: 0;
  }

  .mode-toggle {
    display: flex;
    flex: none;
    gap: 2px;
    padding: 2px;
    border: 1px solid var(--border);
    border-radius: var(--r-md);
    background: var(--bg-surface);
  }

  .mode-btn {
    padding: 4px 12px;
    border-radius: var(--r-sm);
    font-size: 12px;
    color: var(--text-muted);
    transition:
      background var(--t-fast) var(--ease-out),
      color var(--t-fast) var(--ease-out);
  }

  .mode-btn:hover:not(:disabled) {
    color: var(--text);
  }

  .mode-btn.active {
    background: var(--bg-hover);
    color: var(--text);
    font-weight: 600;
  }

  .mode-btn:disabled {
    opacity: 0.5;
  }

  .note {
    margin: 0;
    font-size: 12.5px;
    line-height: 1.5;
    color: var(--text-muted);
  }

  .note.empty {
    padding: 14px;
    border: 1px dashed var(--border-strong);
    border-radius: var(--r-md);
    text-align: center;
  }

  .note code {
    font-family: ui-monospace, monospace;
    font-size: 12px;
  }

  .note.saved {
    color: var(--accent);
  }

  .error {
    margin: 0;
    padding: 8px 10px;
    border-radius: var(--r-sm);
    background: color-mix(in oklab, var(--danger) 14%, transparent);
    color: var(--danger);
    font-size: 12px;
  }

  .viewer {
    max-height: 320px;
    overflow-y: auto;
    padding: 12px 14px;
    border: 1px solid var(--border);
    border-radius: var(--r-md);
    background: var(--bg-surface);
  }

  .viewer-line {
    margin: 0;
    padding: 1.5px 0;
    font-size: 13px;
    line-height: 1.5;
    color: var(--text);
    white-space: pre-wrap;
    word-break: break-word;
  }

  .viewer-line.blank {
    min-height: 1.5em;
  }

  .stamp {
    color: var(--text-faint);
    font-variant-numeric: tabular-nums;
    margin-right: 6px;
  }

  .editor {
    display: flex;
    flex-direction: column;
    gap: 6px;
    max-height: 320px;
    overflow-y: auto;
    padding-right: 2px;
  }

  .edit-row {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .edit-row input {
    min-width: 0;
    padding: 6px 9px;
    border: 1px solid var(--border);
    border-radius: var(--r-md);
    background: var(--bg-surface);
    color: var(--text);
    font-size: 12.5px;
    transition:
      border-color var(--t-fast) var(--ease-out),
      background var(--t-fast) var(--ease-out);
  }

  .edit-row input:hover:not(:disabled) {
    background: var(--bg-hover);
  }

  .edit-row input:focus {
    border-color: var(--accent-soft);
    outline: none;
  }

  .edit-row input:disabled {
    opacity: 0.55;
  }

  .time-input {
    flex: 0 0 92px;
    font-variant-numeric: tabular-nums;
  }

  .text-input {
    flex: 1;
  }

  .row-btn {
    flex: none;
    height: 30px;
    padding-inline: 9px;
    border: 1px solid var(--border);
    border-radius: var(--r-md);
    background: var(--bg-surface);
    color: var(--text-muted);
    font-size: 11.5px;
    transition:
      background var(--t-fast) var(--ease-out),
      color var(--t-fast) var(--ease-out);
  }

  .row-btn:hover:not(:disabled) {
    background: var(--bg-hover);
    color: var(--text);
  }

  .row-btn:disabled {
    opacity: 0.5;
  }

  .icon-row-btn {
    display: grid;
    place-items: center;
    width: 30px;
    padding-inline: 0;
  }

  .edit-actions {
    display: flex;
    gap: 8px;
    margin-top: 4px;
  }

  .paste-box {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding-top: 4px;
    border-top: 1px solid var(--border);
  }

  .paste-field {
    display: flex;
    flex-direction: column;
    gap: 4px;
    min-width: 0;
  }

  .paste-field span {
    font-size: 11px;
    font-weight: 600;
    letter-spacing: 0.04em;
    text-transform: uppercase;
    color: var(--text-faint);
  }

  .paste-field textarea {
    width: 100%;
    min-width: 0;
    padding: 7px 10px;
    border: 1px solid var(--border);
    border-radius: var(--r-md);
    background: var(--bg-surface);
    color: var(--text);
    font-size: 12.5px;
    resize: vertical;
    transition:
      border-color var(--t-fast) var(--ease-out),
      background var(--t-fast) var(--ease-out);
  }

  .paste-field textarea:hover:not(:disabled) {
    background: var(--bg-hover);
  }

  .paste-field textarea:focus {
    border-color: var(--accent-soft);
    outline: none;
  }

  .paste-field textarea:disabled {
    opacity: 0.55;
  }

  .paste-actions {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
  }

  .head-act {
    flex: none;
    height: 30px;
    padding-inline: 10px;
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
    color: var(--text);
  }
</style>
