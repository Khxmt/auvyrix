<script module lang="ts">
  import type { ScanProgress } from './ipc';

  /**
   * The one sentence every screen says about a running scan.
   *
   * This lives in the component's module script, exported, because one
   * caller needs the text without the box: Settings puts it in a
   * `SettingRow` description, which is a plain string. The component below
   * is the same words in a note of its own. One formatter, both surfaces,
   * so the counts cannot drift apart between screens.
   *
   * `files_seen` is clamped to `files_total`: the two counters are sampled
   * from a scan in flight, and a total found by the walk can momentarily
   * lag the reads behind it. "312 of 300 files" is a bug report nobody
   * needs. Null when no scan is running.
   */
  export function scanStatusText(scan: ScanProgress | null): string | null {
    if (!scan?.running) return null;
    const total = scan.files_total;
    // While walking, the total is still growing: counts say how many files
    // have been *found*, never "n of m" — m moves, and progress falling
    // backwards as files are found reads as a bug.
    if (scan.phase === 'walking') {
      const folders = scan.dirs_seen ?? 0;
      const rootNote =
        (scan.roots_total ?? 0) > 0
          ? ` — folder ${(scan.roots_done ?? 0) + 1} of ${scan.roots_total}`
          : '';
      return `Scanning folders${rootNote} — ${total} files found in ${folders} ${folders === 1 ? 'folder' : 'folders'}`;
    }
    if (scan.phase === 'checking') return 'Checking for changes…';
    if (scan.phase === 'removing') return 'Removing missing files…';
    if (total <= 0) return 'Scanning…';
    const seen = Math.min(scan.files_seen, total);
    return `Scanning — ${seen} of ${total} files`;
  }

  /** Determinate progress 0..1, or null while the total is still moving
   *  (the walk) — the bar renders indeterminate then rather than a
   *  percentage that falls as files are found.
   *
   *  A finished scan is determinate at 1 (the bar comes to rest full rather
   *  than reverting to sweeping), and a cancelled or failed one keeps the
   *  fraction it reached. */
  export function scanProgressFraction(scan: ScanProgress | null): number | null {
    if (!scan || scan.files_total <= 0) return null;
    if (scan.phase === 'done') return 1;
    if (scan.phase === 'walking') return null;
    return Math.min(scan.files_seen, scan.files_total) / scan.files_total;
  }
</script>

<script lang="ts">
  /** A running scan, as a note line. Renders nothing when no scan is running,
   *  so a screen can place it unconditionally. */

  import { library } from './stores/library.svelte';

  interface Props {
    /** A sentence after the counters, for a screen where what happens to the
     *  rows on screen matters — Folders, whose rows fill in as tags land. */
    detail?: string;
  }

  let { detail }: Props = $props();

  const text = $derived(scanStatusText(library.scan));
</script>

{#if text}
  <p class="status">{detail ? `${text}. ${detail}` : text}</p>
{/if}

<style>
  .status {
    flex: none;
    margin: 0;
    padding: 9px 12px;
    border: 1px solid var(--border);
    border-radius: var(--r-sm);
    background: var(--bg-surface);
    color: var(--text-muted);
    font-size: 12.5px;
  }
</style>
