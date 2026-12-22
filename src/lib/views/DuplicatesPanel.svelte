<script lang="ts">
  /** Review the duplicate copies the library found, and remove the ones the
   *  user agrees are surplus.
   *
   *  A panel rather than a block under the Songs list: the review is a task
   *  with its own selection, its own confirmation and an irreversible end, and
   *  as an appendix to a fifty-thousand-row list it was both unreachable and
   *  impossible to see whole. Portalled to `<body>` like `ConfirmDialog`, so
   *  it paints above every page layer.
   *
   *  One piece of state carries the whole review: the set of paths ticked for
   *  deletion. A present copy is kept exactly when it is not ticked, so the
   *  green Keep mark and the delete tick are two views of one fact and cannot
   *  contradict each other. The rules around it:
   *
   *  - **The engine advises; the user decides.** The ticks are seeded from each
   *    copy's `keep` flag — one copy per exact group, *every* copy of a release
   *    or variant group — and every one of them can be overruled here.
   *  - **A group never loses its last copy.** The one remaining unticked copy
   *    has its tick disabled: emptying a group is not a thing a stray click may
   *    do, and un-keeping that copy first states what is about to happen.
   *  - **A missing file is not a delete candidate.** There is nothing to
   *    delete; a rescan is what clears the row, and offering it as a deletion
   *    would have the user confirming an action on a file that is not there.
   *
   *  Nothing here computes what a duplicate *is*: grouping, scoring, the
   *  reasons and the advice all come from `library_duplicates`. */

  import Icon from '../icons/Icon.svelte';
  import ConfirmDialog from '../ConfirmDialog.svelte';
  import { library } from '../stores/library.svelte';
  import { toast } from '../stores/toast.svelte';
  import { formatTime } from '../stores/player.svelte';
  import type {
    DuplicateConfidence,
    DuplicateGroup,
    DuplicateTrack,
    LibraryTrack
  } from '../ipc';

  interface Props {
    onClose: () => void;
  }

  let { onClose }: Props = $props();

  type Filter = 'all' | 'exact' | 'release' | 'variant';
  let filter = $state<Filter>('all');

  /** Paths ticked for removal — the review's only real state. Replaced rather
   *  than mutated so the runes system sees the change; a `Set` is not deeply
   *  reactive. */
  let selected = $state<Set<string>>(new Set());
  /** Group id → collapsed. Seeded per result set, not per group. */
  let collapsed = $state<Record<string, boolean>>({});
  /** Groups the user has set aside as reviewed. Local to the panel, not a
   *  mutation of the result: dropping them from the store would replace the
   *  array and reseed the selection the user had just made. */
  let dismissed = $state<Set<string>>(new Set());

  /** Permanent unlink instead of the Recycle Bin. Off every time the panel
   *  opens: this is the one choice that must be made again each session. */
  let permanent = $state(false);

  let confirming = $state(false);
  let busy = $state(false);
  let error = $state<string | null>(null);

  // --- selection seeding ---

  /** The copies of a group that exist on disk, best first — the order Rust
   *  sorted them into. Only these can be kept or deleted. */
  function presentOf(group: DuplicateGroup): DuplicateTrack[] {
    return group.tracks.filter((t) => !t.missing);
  }

  /** The copies the engine advises deleting: present, and not flagged `keep`.
   *  Empty for a release or variant group, where it advises deleting none. */
  function advisedOf(group: DuplicateGroup): DuplicateTrack[] {
    return group.tracks.filter((t) => !t.missing && !t.keep);
  }

  /** Reseed selection whenever a new result set arrives — a fresh scan, or the
   *  pruning that follows a deletion. Compared by identity rather than by
   *  content: the store replaces the array, and anything cheaper would either
   *  miss a rescan or wipe the user's ticks on every unrelated render. */
  let seeded: DuplicateGroup[] | null = null;
  $effect(() => {
    const groups = library.duplicates;
    if (seeded === groups) return;
    seeded = groups;
    const next = new Set<string>();
    for (const group of groups) {
      for (const track of advisedOf(group)) next.add(track.track.path);
    }
    selected = next;
    dismissed = new Set();
    // Expanded while the list is short enough to take in; above that the
    // panel opens as a list of headings the user walks down.
    collapsed =
      groups.length > 20
        ? Object.fromEntries(groups.map((group) => [group.id, true]))
        : {};
  });

  // --- derived views ---

  const groups = $derived(
    library.duplicates.filter(
      (group) =>
        !dismissed.has(group.id) && (filter === 'all' || group.confidence === filter)
    )
  );

  /** Every ticked path that is still a legal candidate. The ticks are the
   *  user's; this is what the deletion actually acts on, so a path that has
   *  since gone missing is dropped rather than carried into a delete. */
  const doomed = $derived.by(() => {
    const paths: string[] = [];
    for (const group of library.duplicates) {
      for (const track of presentOf(group)) {
        if (selected.has(track.track.path)) paths.push(track.track.path);
      }
    }
    return paths;
  });

  const doomedBytes = $derived.by(() => {
    const sizes = new Map<string, number>();
    for (const group of library.duplicates) {
      for (const track of group.tracks) sizes.set(track.track.path, track.size_bytes);
    }
    return doomed.reduce((total, path) => total + (sizes.get(path) ?? 0), 0);
  });

  const totalCopies = $derived(
    library.duplicates.reduce((n, group) => n + group.tracks.length, 0)
  );
  const anyCollapsed = $derived(groups.some((group) => collapsed[group.id]));

  // --- selection actions ---

  function toggle(path: string) {
    const next = new Set(selected);
    if (next.has(path)) next.delete(path);
    else next.add(path);
    selected = next;
  }

  /** Keep one copy: untick it, whatever the engine advised. Ticking is the
   *  checkbox's job, so this only ever makes a group safer. */
  function keepOnly(path: string) {
    if (!selected.has(path)) return;
    const next = new Set(selected);
    next.delete(path);
    selected = next;
  }

  /** Tick or untick a whole group. Ticking leaves the best present copy — the
   *  first, since Rust sorted them — so "select the extras" can never be read
   *  as "select everything". */
  function setGroup(group: DuplicateGroup, on: boolean, into?: Set<string>) {
    const next = into ?? new Set(selected);
    const present = presentOf(group);
    for (const [index, track] of present.entries()) {
      if (on && index > 0) next.add(track.track.path);
      else next.delete(track.track.path);
    }
    if (into === undefined) selected = next;
    return next;
  }

  /** Put every visible group back to what the engine advised: the spare
   *  copies of an exact group ticked, a release or variant group untouched.
   *
   *  Deliberately not "tick everything in sight". A sweep that armed the
   *  acoustic versions and the remasters along with the spares is exactly the
   *  mistake this review exists to prevent, and the per-group checkbox is
   *  there for the user who means it. */
  function applyAdvice() {
    const next = new Set(selected);
    for (const group of groups) {
      for (const track of presentOf(group)) next.delete(track.track.path);
      for (const track of advisedOf(group)) next.add(track.track.path);
    }
    selected = next;
  }

  function clearSelection() {
    const next = new Set(selected);
    for (const group of groups) {
      for (const track of group.tracks) next.delete(track.track.path);
    }
    selected = next;
  }

  /** Set one group aside and drop its ticks with it, so a dismissed group
   *  cannot contribute files to a deletion the user can no longer see. */
  function dismiss(group: DuplicateGroup) {
    setGroup(group, false);
    dismissed = new Set(dismissed).add(group.id);
  }

  function setCollapsedAll(value: boolean) {
    collapsed = Object.fromEntries(groups.map((group) => [group.id, value]));
  }

  // --- deletion ---

  const confirmMessage = $derived(
    permanent
      ? `${doomed.length} ${doomed.length === 1 ? 'file' : 'files'} (${formatBytes(doomedBytes)}) will be deleted from disk permanently. There is no undo — the Recycle Bin will not hold a copy. The copies marked Keep are not touched.`
      : `${doomed.length} ${doomed.length === 1 ? 'file' : 'files'} (${formatBytes(doomedBytes)}) will be moved to the Recycle Bin, where you can restore them. The copies marked Keep are not touched.`
  );

  async function runDelete() {
    busy = true;
    error = null;
    const asked = doomed.length;
    try {
      const report = await library.deleteDuplicateTracks(doomed, permanent);
      confirming = false;
      const removed = report.removed.length;
      const stale = report.already_gone.length;
      const failed = report.failed.length;

      if (removed > 0) {
        const where = permanent ? 'deleted' : 'moved to the Recycle Bin';
        toast.success(`${removed} duplicate ${removed === 1 ? 'file' : 'files'} ${where}.`);
      }
      if (stale > 0) {
        toast.info(
          `${stale} ${stale === 1 ? 'row was' : 'rows were'} already missing from disk and left the library.`
        );
      }
      if (failed > 0) {
        // Named, not counted: "3 files could not be deleted" tells the user
        // nothing they can act on, and the reason is usually "it is playing".
        const first = report.failed[0];
        toast.error(
          failed === 1 && first !== undefined
            ? `${fileName(first.path)} could not be deleted — ${first.error}`
            : `${failed} files could not be deleted. The first: ${fileName(first?.path ?? '')} — ${first?.error ?? 'unknown error'}`,
          { duration: 0 }
        );
      }
      if (removed === 0 && stale === 0 && failed === 0 && asked > 0) {
        toast.warning('Nothing was deleted.');
      }
      if (library.duplicates.length === 0) onClose();
    } catch (e) {
      error = e instanceof Error ? e.message : String(e);
    } finally {
      busy = false;
    }
  }

  // --- formatting ---

  /** What the chip on a group says. The wording separates the two reasons two
   *  rows can look alike: a different pressing of one performance, and a
   *  different performance altogether. */
  function confidenceLabel(confidence: DuplicateConfidence): string {
    if (confidence === 'exact') return 'Same release';
    return confidence === 'release' ? 'Other pressing' : 'Other version';
  }

  function confidenceNote(confidence: DuplicateConfidence): string {
    if (confidence === 'exact') {
      return 'Title, artist, album and length all agree — the extra copies are spares.';
    }
    if (confidence === 'release') {
      return 'The same performance issued differently — a remaster, a reissue, a single against an album cut. Nothing here is preselected.';
    }
    return 'Different performances of one song — acoustic, live, instrumental, demo or remix. Not duplicates: every copy is kept.';
  }

  /** Binary units, which is what Explorer shows for the same file, so the two
   *  do not disagree about how much a deletion reclaims. */
  function formatBytes(bytes: number): string {
    if (bytes <= 0) return '—';
    const units = ['B', 'KB', 'MB', 'GB', 'TB'];
    let value = bytes;
    let unit = 0;
    while (value >= 1024 && unit < units.length - 1) {
      value /= 1024;
      unit += 1;
    }
    return `${value >= 100 || unit === 0 ? Math.round(value) : value.toFixed(1)} ${units[unit]}`;
  }

  function fileName(path: string): string {
    return path.split(/[\\/]/).at(-1) ?? path;
  }

  function folderOf(path: string): string {
    const parts = path.split(/[\\/]/);
    parts.pop();
    return parts.join('\\');
  }

  /** Codec and resolution in one chip: "FLAC 24/96", "MP3 44.1". */
  function formatOf(track: LibraryTrack): string {
    const khz =
      track.sample_rate > 0
        ? track.sample_rate % 1000 === 0
          ? `${track.sample_rate / 1000}`
          : (track.sample_rate / 1000).toFixed(1)
        : '';
    const depth = track.bit_depth > 0 ? `${track.bit_depth}/` : '';
    return [track.codec.toUpperCase(), khz === '' ? '' : `${depth}${khz}`]
      .filter((part) => part !== '')
      .join(' ');
  }

  function onKeyDown(event: KeyboardEvent) {
    if (event.key === 'Escape' && !confirming && !busy) {
      event.preventDefault();
      onClose();
    }
  }

  /** Focus moves into the panel on open and back to whatever opened it on
   *  close — the review is modal, and a Tab from the Songs toolbar must not
   *  land behind the scrim. */
  let card = $state<HTMLDivElement | undefined>(undefined);
  $effect(() => {
    const opener = document.activeElement;
    card?.focus();
    return () => {
      if (opener instanceof HTMLElement && opener.isConnected) opener.focus();
    };
  });

  function portal(node: HTMLElement) {
    document.body.appendChild(node);
    return () => node.remove();
  }
</script>

<svelte:window onkeydown={onKeyDown} />

<div class="scrim" {@attach portal} role="presentation" onclick={(e) => { if (e.target === e.currentTarget && !busy) onClose(); }}>
  <div
    bind:this={card}
    class="panel"
    role="dialog"
    aria-modal="true"
    aria-labelledby="dup-title"
    tabindex="-1"
  >
    <header class="head">
      <span class="mark" aria-hidden="true"><Icon name="copies" size={16} /></span>
      <h2 id="dup-title">Duplicate songs</h2>
      {#if library.duplicates.length > 0}
        <span class="tally">
          {library.duplicates.length}
          {library.duplicates.length === 1 ? 'group' : 'groups'} · {totalCopies} copies
        </span>
      {/if}
      <button class="icon" onclick={() => library.findDuplicates()} disabled={library.duplicatesLoading} title="Scan the library again" aria-label="Scan the library again">
        <Icon name="repeat" size={14} />
      </button>
      <button class="icon" onclick={onClose} title="Close" aria-label="Close duplicate review">
        <Icon name="close" size={14} />
      </button>
    </header>

    {#if library.duplicatesLoading}
      <p class="state">Scanning the library…</p>
    {:else if library.duplicates.length === 0}
      <p class="state">No duplicates found. Every indexed recording appears once.</p>
    {:else}
      <div class="tools">
        <div class="tabs" role="group" aria-label="Filter duplicate groups">
          {#each [['all', 'All'], ['exact', 'Same release'], ['release', 'Other pressings'], ['variant', 'Other versions']] as const as [value, label] (value)}
            <button class="tab" class:on={filter === value} onclick={() => (filter = value as Filter)}>
              {label}
            </button>
          {/each}
        </div>
        <button class="link" onclick={applyAdvice} title="Tick the spare copies of every exact duplicate, and nothing else">
          Suggested
        </button>
        <button class="link" onclick={clearSelection}>Clear</button>
        <button class="link" onclick={() => setCollapsedAll(!anyCollapsed)}>
          {anyCollapsed ? 'Expand all' : 'Collapse all'}
        </button>
        {#if dismissed.size > 0}
          <button class="link" onclick={() => (dismissed = new Set())}>
            Show {dismissed.size} hidden
          </button>
        {/if}
      </div>

      <div class="groups">
        {#each groups as group (group.id)}
          {@const present = presentOf(group)}
          {@const picked = present.filter((t) => selected.has(t.track.path)).length}
          {@const extras = Math.max(present.length - 1, 0)}
          <article class="group">
            <div class="row group-row">
              <button
                class="twist"
                class:open={!collapsed[group.id]}
                onclick={() => (collapsed = { ...collapsed, [group.id]: !collapsed[group.id] })}
                aria-expanded={!collapsed[group.id]}
                aria-label={collapsed[group.id] ? `Show the copies of ${group.key}` : `Hide the copies of ${group.key}`}
              >
                <Icon name="chevronDown" size={13} />
              </button>
              <input
                class="tick"
                type="checkbox"
                checked={extras > 0 && picked === extras}
                indeterminate={picked > 0 && picked < extras}
                disabled={extras === 0}
                onchange={(e) => setGroup(group, e.currentTarget.checked)}
                aria-label="Select every copy of {group.key} but the best one"
              />
              <span class="label" title={group.key}>{group.key}</span>
              <span class="conf conf--{group.confidence}" title={confidenceNote(group.confidence)}>
                {confidenceLabel(group.confidence)}
              </span>
              <span class="meta">{group.tracks.length} copies</span>
              <span class="meta pick" class:armed={picked > 0}>{picked} selected</span>
              <button
                class="icon small"
                onclick={() => dismiss(group)}
                title="Set this group aside"
                aria-label="Set {group.key} aside"
              >
                <Icon name="close" size={12} />
              </button>
            </div>

            {#if !collapsed[group.id]}
              {#each group.tracks as copy (copy.track.path)}
                {@const kept = !copy.missing && !selected.has(copy.track.path)}
                {@const last = kept && picked >= present.length - 1}
                <div class="row copy" class:keeper={kept} class:gone={copy.missing}>
                  <button
                    class="keep"
                    class:on={kept}
                    disabled={copy.missing || kept}
                    onclick={() => keepOnly(copy.track.path)}
                    title={copy.missing
                      ? 'This file is no longer on disk'
                      : kept
                        ? 'Kept'
                        : 'Keep this copy'}
                    aria-label="Keep {fileName(copy.track.path)}"
                    aria-pressed={kept}
                  >
                    {#if kept}<Icon name="check" size={12} />{/if}
                  </button>
                  {#if copy.missing}
                    <span class="tick-space" aria-hidden="true"></span>
                  {:else}
                    <input
                      class="tick"
                      type="checkbox"
                      checked={selected.has(copy.track.path)}
                      disabled={last}
                      onchange={() => toggle(copy.track.path)}
                      title={last ? 'A group keeps at least one copy' : 'Delete this copy'}
                      aria-label="Delete {fileName(copy.track.path)}"
                    />
                  {/if}
                  <span class="file" title={copy.track.path}>
                    <span class="name">{fileName(copy.track.path)}</span>
                    <span class="dir">{folderOf(copy.track.path)}</span>
                  </span>
                  <span class="chip">{formatOf(copy.track)}</span>
                  {#if copy.bitrate_kbps > 0}
                    <span class="meta num">{copy.bitrate_kbps} kbps</span>
                  {/if}
                  <span class="meta num">{formatTime(copy.track.duration)}</span>
                  <span class="meta num size">{copy.missing ? '—' : formatBytes(copy.size_bytes)}</span>
                  <span class="why" title={copy.reasons.join(' · ')}>
                    {copy.missing ? 'file is missing' : (copy.reasons[0] ?? '')}
                  </span>
                </div>
              {/each}
            {/if}
          </article>
        {/each}
      </div>

      <footer class="foot">
        <label class="perm">
          <input type="checkbox" bind:checked={permanent} />
          <span>Delete permanently (skip the Recycle Bin)</span>
        </label>
        <span class="sum" aria-live="polite">
          {doomed.length} selected · {formatBytes(doomedBytes)}
        </span>
        <button class="act" onclick={onClose}>Close</button>
        <button
          class="act go"
          disabled={doomed.length === 0 || busy}
          onclick={() => (confirming = true)}
        >
          <Icon name="trash" size={14} />
          {permanent ? 'Delete' : 'Move to Recycle Bin'}
        </button>
      </footer>
    {/if}
  </div>
</div>

{#if confirming}
  <ConfirmDialog
    title={permanent ? 'Delete these files permanently?' : 'Move these files to the Recycle Bin?'}
    message={confirmMessage}
    confirmLabel={permanent ? 'Delete permanently' : 'Move to Recycle Bin'}
    {busy}
    {error}
    onConfirm={runDelete}
    onCancel={() => {
      if (busy) return;
      confirming = false;
      error = null;
    }}
  />
{/if}

<style>
  .scrim {
    position: fixed;
    inset: 0;
    z-index: var(--z-popup);
    display: grid;
    place-items: center;
    padding: 28px 24px;
    background: rgb(0 0 0 / 0.46);
    animation: fade var(--t-fast) var(--ease-out);
  }

  .panel {
    width: min(920px, 100%);
    max-height: 100%;
    display: flex;
    flex-direction: column;
    min-height: 0;
    border: 1px solid var(--border);
    border-radius: var(--r-lg);
    background: var(--bg-elevated);
    box-shadow: var(--shadow-3);
    color: var(--text);
    overflow: hidden;
    animation: rise var(--t-fast) var(--ease-out);
  }

  /* --- header --- */

  .head {
    flex: none;
    display: flex;
    align-items: center;
    gap: 9px;
    padding: 10px 10px 10px 14px;
    border-bottom: 1px solid var(--border);
  }

  .mark {
    display: grid;
    place-items: center;
    color: var(--accent);
  }

  h2 {
    margin: 0;
    font-family: var(--font-display);
    font-size: 14.5px;
    font-weight: 600;
  }

  .tally {
    margin-right: auto;
    font-size: 11.5px;
    color: var(--text-faint);
    font-variant-numeric: tabular-nums;
  }

  .icon {
    flex: none;
    display: grid;
    place-items: center;
    width: var(--ctl-size-sm);
    height: var(--ctl-size-sm);
    border: 1px solid transparent;
    border-radius: var(--r-sm);
    color: var(--text-muted);
    transition:
      background var(--t-fast) var(--ease-out),
      color var(--t-fast) var(--ease-out);
  }

  .icon:hover:not(:disabled) {
    background: var(--bg-hover);
    color: var(--text);
  }

  .icon:disabled {
    opacity: 0.45;
  }

  .icon.small {
    width: 20px;
    height: 20px;
  }

  .state {
    margin: 0;
    padding: 26px 16px;
    text-align: center;
    font-size: 12.5px;
    color: var(--text-muted);
  }

  /* --- tools --- */

  .tools {
    flex: none;
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 8px 12px;
    border-bottom: 1px solid var(--border);
    background: var(--bg-surface);
  }

  .tabs {
    display: flex;
    gap: 2px;
    margin-right: auto;
    padding: 2px;
    border: 1px solid var(--border);
    border-radius: var(--r-sm);
  }

  .tab {
    padding: 0 10px;
    height: 24px;
    border-radius: calc(var(--r-sm) - 2px);
    font-size: 11.5px;
    color: var(--text-muted);
    transition:
      background var(--t-fast) var(--ease-out),
      color var(--t-fast) var(--ease-out);
  }

  .tab:hover {
    color: var(--text);
  }

  .tab.on {
    background: var(--bg-selected);
    color: var(--text);
  }

  .link {
    padding: 0 8px;
    height: 24px;
    border-radius: var(--r-sm);
    font-size: 11.5px;
    color: var(--text-muted);
    transition:
      background var(--t-fast) var(--ease-out),
      color var(--t-fast) var(--ease-out);
  }

  .link:hover {
    background: var(--bg-hover);
    color: var(--text);
  }

  /* --- groups --- */

  .groups {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: 6px 6px 10px;
  }

  .group {
    margin: 4px 0 0;
    border: 1px solid var(--border);
    border-radius: var(--r-sm);
    background: var(--bg-surface);
    overflow: hidden;
  }

  /* One grid for both row kinds, so the file column and the numbers line up
     between a heading and the copies under it. */
  .row {
    display: flex;
    align-items: center;
    gap: 8px;
    height: 30px;
    padding: 0 9px;
    font-size: 12px;
  }

  .group-row {
    border-bottom: 1px solid transparent;
    background: color-mix(in oklab, var(--bg-elevated) 55%, transparent);
  }

  .twist {
    flex: none;
    display: grid;
    place-items: center;
    width: 20px;
    height: 20px;
    border-radius: var(--r-xs);
    color: var(--text-faint);
    /* Rotation, not a second glyph: transform is the only cheap animation in
       WebView2. */
    transform: rotate(-90deg);
    transition: transform var(--t-fast) var(--ease-out);
  }

  .twist.open {
    transform: rotate(0deg);
  }

  .twist:hover {
    color: var(--text);
  }

  .label {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-weight: 600;
    color: var(--text);
  }

  .conf {
    flex: none;
    padding: 1px 6px;
    border: 1px solid var(--border);
    border-radius: var(--r-xs);
    font-size: 9.5px;
    font-weight: 700;
    letter-spacing: 0.04em;
    text-transform: uppercase;
    color: var(--text-faint);
  }

  .conf--exact {
    color: var(--success);
    border-color: color-mix(in oklab, var(--success) 35%, transparent);
  }

  .conf--release {
    color: var(--warning);
    border-color: color-mix(in oklab, var(--warning) 35%, transparent);
  }

  /* A variant is not a duplicate, so it is marked in the accent rather than a
     caution colour: there is nothing here to fix. */
  .conf--variant {
    color: var(--accent);
    border-color: color-mix(in oklab, var(--accent) 40%, transparent);
  }

  .meta {
    flex: none;
    font-size: 11px;
    color: var(--text-faint);
    white-space: nowrap;
  }

  .num {
    font-variant-numeric: tabular-nums;
    text-align: right;
  }

  .size {
    width: 58px;
  }

  .pick {
    width: 74px;
    text-align: right;
  }

  .pick.armed {
    color: var(--danger);
  }

  /* --- one copy --- */

  .copy {
    border-top: 1px solid color-mix(in oklab, var(--border) 60%, transparent);
    color: var(--text-muted);
  }

  .copy:hover {
    background: var(--bg-hover);
  }

  .copy.keeper {
    background: color-mix(in oklab, var(--success) 9%, transparent);
  }

  .copy.gone {
    opacity: 0.6;
  }

  /* The keep control is a toggle, not a tick: it says which copy survives, and
     clicking another one moves it. */
  .keep {
    flex: none;
    display: grid;
    place-items: center;
    width: 18px;
    height: 18px;
    border: 1px solid var(--border-strong);
    border-radius: var(--r-full);
    color: var(--on-accent);
    transition:
      background var(--t-fast) var(--ease-out),
      border-color var(--t-fast) var(--ease-out);
  }

  .keep:hover:not(:disabled) {
    border-color: var(--success);
  }

  .keep.on {
    background: var(--success);
    border-color: var(--success);
  }

  /* Already kept is the resting state, not a dimmed one: the control is
     disabled because there is nothing left for it to do. */
  .keep:disabled {
    opacity: 0.35;
  }

  .keep.on:disabled {
    opacity: 1;
  }

  .tick {
    flex: none;
    width: 14px;
    height: 14px;
    accent-color: var(--danger);
    cursor: pointer;
  }

  .tick:disabled {
    cursor: default;
    opacity: 0.3;
  }

  .tick-space {
    flex: none;
    width: 14px;
  }

  .file {
    flex: 1;
    min-width: 0;
    display: flex;
    align-items: baseline;
    gap: 8px;
    overflow: hidden;
  }

  .name {
    flex: none;
    max-width: 55%;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    color: var(--text);
  }

  /* The folder is the only thing that distinguishes two copies of one track,
     so it is shown from the right — the end of the path is the part that
     differs, and a left-truncated one reads as the same folder twice. */
  .dir {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    direction: rtl;
    text-align: left;
    font-size: 11px;
    color: var(--text-faint);
  }

  .chip {
    flex: none;
    padding: 1px 6px;
    border: 1px solid var(--border);
    border-radius: var(--r-xs);
    font-size: 9.5px;
    font-weight: 700;
    letter-spacing: 0.03em;
    color: var(--text-faint);
    white-space: nowrap;
  }

  .why {
    flex: none;
    width: 150px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: 10.5px;
    color: var(--accent);
    text-align: right;
  }

  .copy.gone .why {
    color: var(--warning);
  }

  /* --- footer --- */

  .foot {
    flex: none;
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 9px 12px;
    border-top: 1px solid var(--border);
    background: var(--bg-surface);
  }

  .perm {
    display: flex;
    align-items: center;
    gap: 6px;
    font-size: 11.5px;
    color: var(--text-muted);
    cursor: pointer;
  }

  .perm input {
    width: 14px;
    height: 14px;
    accent-color: var(--danger);
    cursor: pointer;
  }

  .sum {
    margin-left: auto;
    font-size: 12px;
    color: var(--text);
    font-variant-numeric: tabular-nums;
  }

  .act {
    display: inline-flex;
    align-items: center;
    gap: 7px;
    height: var(--ctl-size);
    padding-inline: 13px;
    border: 1px solid var(--border);
    border-radius: var(--r-md);
    background: var(--bg-elevated);
    color: var(--text);
    font-size: 12.5px;
    transition:
      background var(--t-fast) var(--ease-out),
      color var(--t-fast) var(--ease-out),
      border-color var(--t-fast) var(--ease-out);
  }

  .act:hover:not(:disabled) {
    background: var(--bg-hover);
  }

  .act.go {
    border-color: color-mix(in oklab, var(--danger) 42%, var(--border));
    color: var(--danger);
  }

  .act.go:hover:not(:disabled) {
    background: color-mix(in oklab, var(--danger) 14%, transparent);
  }

  .act:disabled {
    opacity: 0.45;
  }

  @media (width < 760px) {
    .dir,
    .why {
      display: none;
    }
    .pick {
      width: auto;
    }
  }

  @keyframes fade {
    from {
      opacity: 0;
    }
  }

  @keyframes rise {
    from {
      opacity: 0;
      transform: translateY(8px) scale(0.985);
    }
  }
</style>
