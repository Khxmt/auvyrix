/** LRC text ⇄ editor lines, for the song-information Lyrics tab.
 *
 *  The editor works on the file’s raw lyrics text, not on the playback
 *  parser’s output (`library::lyrics::parse_lyrics`): that parser sorts timed
 *  lines, drops untimed ones when any line is timed, and never surfaces
 *  metadata tags — all right for following playback, all lossy for editing.
 *  Here every source line survives as one editor row, so saving writes back
 *  what was read, plus the user’s edits:
 *
 *  - a timed line becomes a row whose `time` is `mm:ss.xx` (canonicalised —
 *    `[0:1.5]` and `[00:01.50]` are the same stamp on the way in) and whose
 *    `text` is everything after the stamp, per-word `<…>` tags included;
 *  - a line carrying several stamps (`[00:05.00][00:40.00]chorus`) becomes
 *    one row per stamp, the way the playback parser expands it;
 *  - anything else — plain lines, blank lines, and metadata (`[ti:…]`,
 *    `[offset:+120]`) — is a row with an empty `time` and the whole line as
 *    its text, written back verbatim.
 *
 *  An empty `time` is a plain line. A non-empty one must parse
 *  (`parseLrcTime`) or the editor refuses the save rather than dropping the
 *  stamp silently. */

export interface LyricsEditorLine {
  /** `mm:ss.xx`, or empty for a plain/metadata line. */
  time: string;
  text: string;
}

const TIME_PATTERN = /^(\d{1,3}):(\d{2})(?:[.:](\d{1,3}))?$/;
const STAMP_PATTERN = /^\[([^\]]+)\]/;

/** Seconds for an `mm:ss[.xx]` stamp, or null when the text is not one.
 *  Seconds past 59 are not a stamp. A one-digit fraction is tenths and a
 *  three-digit one milliseconds, matching how LRC writers emit both. */
export function parseLrcTime(text: string): number | null {
  const match = TIME_PATTERN.exec(text.trim());
  if (!match) return null;
  const minutes = Number(match[1]);
  const seconds = Number(match[2]);
  if (seconds > 59) return null;
  const frac = match[3] ?? '';
  const fraction = frac ? Number(frac) / 10 ** frac.length : 0;
  return minutes * 60 + seconds + fraction;
}

/** Canonical `mm:ss.xx` for a position in seconds — the stamp the editor
 *  shows and the “now” button writes. Centiseconds, rounded. */
export function formatLrcTime(seconds: number): string {
  if (!Number.isFinite(seconds) || seconds < 0) return '00:00.00';
  const centiseconds = Math.round(seconds * 100);
  const minutes = Math.floor(centiseconds / 6000);
  const secs = Math.floor((centiseconds % 6000) / 100);
  const frac = centiseconds % 100;
  return `${String(minutes).padStart(2, '0')}:${String(secs).padStart(2, '0')}.${String(frac).padStart(2, '0')}`;
}

/** Parse raw LRC text into editor rows. Trailing blank rows are dropped (a
 *  final newline is punctuation, not a line); blank rows between verses
 *  stay. */
export function parseLyricsText(text: string): LyricsEditorLine[] {
  const normalised = text.replace(/\r\n/g, '\n').replace(/\r/g, '\n');
  const rows: LyricsEditorLine[] = [];

  for (const raw of normalised.split('\n')) {
    let rest = raw;
    const stamps: string[] = [];
    // Leading stamps only, and only while each bracket holds a real time —
    // the first non-time bracket (`[ti:…]`) ends the run and the whole line
    // stays a plain row, exactly as written.
    for (;;) {
      const trimmed = rest.trimStart();
      const match = STAMP_PATTERN.exec(trimmed);
      if (!match?.[1]) break;
      const seconds = parseLrcTime(match[1]);
      if (seconds === null) break;
      stamps.push(formatLrcTime(seconds));
      rest = trimmed.slice(match[0].length);
    }

    if (stamps.length === 0) {
      rows.push({ time: '', text: raw });
    } else {
      for (const time of stamps) rows.push({ time, text: rest });
    }
  }

  while (rows.length > 0 && rows.at(-1)?.time === '' && rows.at(-1)?.text.trim() === '') {
    rows.pop();
  }
  return rows;
}

/** Serialise editor rows back to lyric text in `format` (default `'lrc'` —
 *  what an embedded-tag save writes). Trailing blank rows are dropped so
 *  saving never grows a tail of empty lines. The caller validates times
 *  first (see the module note): an unparseable stamp is written as a plain
 *  line here rather than guessed at. */
export function buildLyricsText(
  lines: readonly LyricsEditorLine[],
  format: 'lrc' | 'krc' = 'lrc'
): string {
  if (format === 'krc') return buildKrcText(lines);
  const rows = trimmedRows(lines);
  const text = rows
    .map((line) => {
      const seconds = line.time.trim() ? parseLrcTime(line.time) : null;
      return seconds === null ? line.text : `[${formatLrcTime(seconds)}]${line.text}`;
    })
    .join('\n');
  return text ? `${text}\n` : '';
}

/** Rows with the trailing blank tail dropped — shared by both serializers. */
function trimmedRows(lines: readonly LyricsEditorLine[]): LyricsEditorLine[] {
  const rows = [...lines];
  while (rows.length > 0 && rows.at(-1)?.time.trim() === '' && rows.at(-1)?.text.trim() === '') {
    rows.pop();
  }
  return rows;
}

/** Editor rows → KRC text: the inverse of `parseKrcText`. Line stamps become
 *  `[startMs,durationMs]`, each enhanced-LRC word tag `<mm:ss.xx>` becomes
 *  `<startMs,durationMs,0>`, and text before the first word tag is kept
 *  verbatim. Durations are measured, not declared by the editor: a line’s
 *  (or word’s) duration runs to the next stamp, with a 5 s allowance for the
 *  last line and 100 ms for a word whose successor stamp does not advance.
 *  Plain rows (metadata included) pass through as their text. */
function buildKrcText(lines: readonly LyricsEditorLine[]): string {
  const rows = trimmedRows(lines);
  const starts = rows.map((line) => {
    const seconds = line.time.trim() ? parseLrcTime(line.time) : null;
    return seconds === null ? null : Math.round(seconds * 1000);
  });

  const text = rows
    .map((line, i) => {
      const startMs = starts[i];
      if (startMs === null || startMs === undefined) return line.text;

      let endMs = startMs + 5000;
      for (let j = i + 1; j < starts.length; j += 1) {
        const later = starts[j];
        if (later !== null && later !== undefined && later > startMs) {
          endMs = later;
          break;
        }
      }

      const words = [...line.text.matchAll(/<(\d{1,3}:\d{2}(?:[.:]\d{1,3})?)>/g)]
        .map((match) => {
          const seconds = parseLrcTime(match[1] ?? '');
          return seconds === null
            ? null
            : { index: match.index, length: match[0].length, ms: Math.round(seconds * 1000) };
        })
        .filter((word) => word !== null);

      let body = line.text;
      if (words.length > 0) {
        body = line.text.slice(0, words[0]?.index ?? 0);
        words.forEach((word, w) => {
          if (!word) return;
          const segmentEnd = words[w + 1]?.index ?? line.text.length;
          const nextMs = words[w + 1]?.ms ?? endMs;
          const duration = nextMs > word.ms ? nextMs - word.ms : 100;
          body += `<${word.ms},${duration},0>${line.text.slice(word.index + word.length, segmentEnd)}`;
        });
      }
      return `[${startMs},${Math.max(endMs - startMs, 1)}]${body}`;
    })
    .join('\n');
  return text ? `${text}\n` : '';
}

/** Which file format the current editor rows should export as: `'krc'` when
 *  they carry word-level karaoke timing (the one thing LRC-as-plain-lines
 *  would only half-express and a karaoke player wants in KRC), `'lrc'`
 *  otherwise — timed and plain lyrics alike. This is the export dialog’s
 *  default extension; the user can still rename it there, in which case the
 *  chosen extension drives the conversion instead. */
export function detectExportFormat(lines: readonly LyricsEditorLine[]): 'lrc' | 'krc' {
  return hasWordTags(lines) ? 'krc' : 'lrc';
}

/** Timed rows first, in time order (stable for equal stamps), then the plain
 *  rows in their existing order. What a “sort” button in the editor offers:
 *  playback order for the timed body of a synced lyric without shuffling
 *  metadata or verse breaks that carry no time. */
export function sortLyricsLines(lines: readonly LyricsEditorLine[]): LyricsEditorLine[] {
  const timed: { line: LyricsEditorLine; seconds: number; order: number }[] = [];
  const plain: LyricsEditorLine[] = [];
  lines.forEach((line, order) => {
    const seconds = line.time.trim() ? parseLrcTime(line.time) : null;
    if (seconds === null) plain.push(line);
    else timed.push({ line, seconds, order });
  });
  timed.sort((a, b) => a.seconds - b.seconds || a.order - b.order);
  return [...timed.map((entry) => entry.line), ...plain];
}

/** A per-word karaoke stamp inside a row’s text (`<mm:ss.xx>word`), or null
 *  when the text carries none. Word stamps are preserved verbatim by every
 *  parser and builder here — the editor keeps them, the viewer strips them
 *  for display (`stripWordTags`). */
const WORD_TAG_PATTERN = /<\d{1,3}:\d{2}(?:[.:]\d{1,3})?>/;

/** True when any row’s text carries word-level karaoke timing. */
export function hasWordTags(lines: readonly LyricsEditorLine[]): boolean {
  return lines.some((line) => WORD_TAG_PATTERN.test(line.text));
}

/** A row’s text with its word stamps removed, for the viewer. The stored
 *  text is untouched — this is display only, like `display-title.ts`. */
export function stripWordTags(text: string): string {
  return text.replace(/<\d{1,3}:\d{2}(?:[.:]\d{1,3})?>/g, '');
}

/** SubRip (`hh:mm:ss,mmm --> hh:mm:ss,mmm`) → editor rows. A cue’s start is
 *  its stamp; its text lines join with a space, as one sung line. Cues with
 *  no parseable timing line are skipped rather than guessed at. */
export function parseSrtText(text: string): LyricsEditorLine[] {
  const normalised = text.replace(/^\uFEFF/, '').replace(/\r\n/g, '\n').replace(/\r/g, '\n');
  const rows: LyricsEditorLine[] = [];
  for (const block of normalised.split(/\n\s*\n/)) {
    const blockLines = block.split('\n').filter((line) => line.trim() !== '');
    const timingAt = blockLines.findIndex((line) => line.includes('-->'));
    if (timingAt < 0) continue;
    const stamp = /(\d{1,3}):(\d{2}):(\d{2})[,.](\d{1,3})/.exec(blockLines[timingAt] ?? '');
    if (!stamp) continue;
    const seconds =
      Number(stamp[1]) * 3600 +
      Number(stamp[2]) * 60 +
      Number(stamp[3]) +
      Number(stamp[4]) / 10 ** (stamp[4]?.length ?? 0);
    const body = blockLines
      .slice(timingAt + 1)
      .join(' ')
      .replace(/\s+/g, ' ')
      .trim();
    rows.push({ time: formatLrcTime(seconds), text: body });
  }
  return rows;
}

/** Plain (unencrypted) KRC → editor rows. KRC stamps are milliseconds:
 *  `[start,duration]…` opens a line and `<start,duration,0>word` marks each
 *  word. The line stamp becomes the row’s time and every word stamp is
 *  rewritten as an enhanced-LRC `<mm:ss.xx>` tag, so the saved text keeps
 *  its karaoke timing. Metadata lines pass through as plain rows, except
 *  `[language:…]`, whose base64 translation blob means nothing in LRC and
 *  is dropped. An encrypted KRC (binary garbage) matches no lyric line and
 *  comes back empty — the caller reports that rather than importing noise. */
export function parseKrcText(text: string): LyricsEditorLine[] {
  const normalised = text.replace(/^\uFEFF/, '').replace(/\r\n/g, '\n').replace(/\r/g, '\n');
  const rows: LyricsEditorLine[] = [];
  let timed = 0;

  for (const raw of normalised.split('\n')) {
    const line = raw.trim();
    if (line === '') {
      rows.push({ time: '', text: '' });
      continue;
    }
    const meta = /^\[([A-Za-z]+):/.exec(line);
    if (meta && parseLrcTime(meta[1] ?? '') === null && !/^\[\d+,\d+/.test(line)) {
      if ((meta[1] ?? '').toLowerCase() !== 'language') rows.push({ time: '', text: line });
      continue;
    }
    const lyric = /^\[(\d+),(\d+)[^\]]*\](.*)$/.exec(line);
    if (!lyric) {
      rows.push({ time: '', text: raw });
      continue;
    }
    const body = (lyric[3] ?? '').replace(/<(\d+),(\d+)[^>]*>/g, (_tag, ms: string) =>
      `<${formatLrcTime(Number(ms) / 1000)}>`
    );
    rows.push({ time: formatLrcTime(Number(lyric[1]) / 1000), text: body });
    timed += 1;
  }

  if (timed === 0) return [];
  while (rows.length > 0 && rows.at(-1)?.time === '' && rows.at(-1)?.text.trim() === '') {
    rows.pop();
  }
  return rows;
}

/** The lyric formats import can tell apart. `'lrc'` covers plain text too —
 *  untimed lines need no other name. */
export type LyricsFormat = 'lrc' | 'krc' | 'srt';

/** Detect a lyric text’s format from its **content first**, extension only
 *  as the fallback. Content wins because files lie about their names in
 *  both directions this matters: a karaoke export saved as `.lrc` still
 *  carries `[startMs,durationMs]` KRC lines, and an `.srt` renamed to
 *  `.txt` still carries `hh:mm:ss,mmm -->` cues — while an extension alone
 *  says nothing about either. The shapes are disjoint by construction (SRT
 *  arrows, KRC comma-milliseconds, LRC `[mm:ss.xx]`/`[ti:…]`), so sniffing
 *  in this order cannot misread a well-formed file of another kind. */
export function detectLyricsFormat(text: string, filename = ''): LyricsFormat {
  if (/\d{1,3}:\d{2}:\d{2}[,.]\d{1,3}\s*-->/.test(text)) return 'srt';
  if (/^\[\d+,\d+[^\]]*\]/m.test(text)) return 'krc';
  if (/^\[\d{1,3}:\d{2}(?:[.:]\d{1,3})?\]/m.test(text)) return 'lrc';
  const extension = filename.split(/[\\/]/).at(-1)?.split('.').at(-1)?.toLowerCase() ?? '';
  if (extension === 'srt') return 'srt';
  if (extension === 'krc') return 'krc';
  return 'lrc';
}

/** Parse imported lyrics text — a picked file or a paste — in whatever
 *  format [`detectLyricsFormat`] finds in it. A KRC that yields no timed
 *  rows (encrypted) stays empty rather than falling back to garbage rows. */
export function parseImportedLyrics(text: string, filename = ''): LyricsEditorLine[] {
  switch (detectLyricsFormat(text, filename)) {
    case 'srt':
      return parseSrtText(text);
    case 'krc':
      return parseKrcText(text);
    default:
      return parseLyricsText(text);
  }
}

/** True when at least one row carries a valid time — the file has synced
 *  lyrics as far as the editor is concerned. */
export function hasTimedLines(lines: readonly LyricsEditorLine[]): boolean {
  return lines.some((line) => line.time.trim() !== '' && parseLrcTime(line.time) !== null);
}
