/** The song title as the now-playing surfaces show it: without its track
 *  number.
 *
 *  The number arrives by two routes. An untagged file’s title *is* its file
 *  name, and files are very often named `03 Temptation.flac` or
 *  `03 - Temptation.flac`; a tagged file can also carry the number inside its
 *  title tag. Either way the footer bar and the main player show the bare
 *  title — the track number lives in the track list’s own column and in the
 *  tag editor, where it belongs.
 *
 *  Display only. Nothing here rewrites the title it was handed: the library
 *  row, the engine snapshot and the file all keep what they had, and the tag
 *  editor edits the stored title, number and all.
 *
 *  When the track’s declared number is known it is the only prefix stripped:
 *  a title legitimately starting with a different number (`99 Luftballons`,
 *  track 9) is the song’s name, not its position. When the number is not
 *  known — a file played from Folders before it was ever scanned — a leading
 *  1–3 digit prefix followed by a separator or whitespace is read as the
 *  track number a file name carries. Four or more digits never strip, so
 *  `2001 …` keeps its year. */

/** Separators that can sit between a file name’s track number and its title. */
const SEPARATOR = String.raw`(?:\s*[-–—._:]\s*|\s+)`;

/** Strip a leading track-number prefix from `title`. `trackNo` is the file’s
 *  declared track number when the library knows it, else null. */
export function displayTitle(title: string, trackNo: number | null): string {
  const trimmed = title.trim();
  if (!trimmed) return trimmed;

  if (trackNo !== null) {
    // The declared number itself, zero-padded or not (`03`, `3`), followed by
    // a separator or whitespace and a non-empty remainder. Anchored to the
    // number's own digits so `3` never eats the front of `30 …`.
    const prefix = new RegExp(String.raw`^0*${trackNo}${SEPARATOR}(.+)$`);
    const match = trimmed.match(prefix);
    return match?.[1] ? match[1].trim() : trimmed;
  }

  const untagged = trimmed.match(new RegExp(String.raw`^\d{1,3}${SEPARATOR}(.+)$`));
  return untagged?.[1] ? untagged[1].trim() : trimmed;
}
