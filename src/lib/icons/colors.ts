/** A colour per icon, for the "Icon colours" appearance setting.
 *
 *  Random-looking, not random: the hue is a hash of the icon's name, so a
 *  given icon is the same colour on every render, in every skin and between
 *  runs. A value drawn from `Math.random()` would re-roll on every component
 *  update — the rail would flicker through hues as it re-rendered, and two
 *  screens would disagree about what colour "Albums" is.
 *
 *  Only the hue is free. Lightness and chroma come from `--icon-tint-l` and
 *  `--icon-tint-c` in tokens.css, which the light theme restates, so every
 *  generated colour holds its contrast against the surface it sits on rather
 *  than landing wherever the hash points. That is also why this returns a
 *  colour in oklch and not hex: hex would have to pick a lightness here, in
 *  TypeScript, and could not follow the theme.
 */

/** FNV-1a over the name. Chosen for being short and well-spread over strings
 *  this size; nothing here is a checksum, so the hash only has to scatter. */
function hash(name: string): number {
  let h = 0x811c9dc5;
  for (let i = 0; i < name.length; i += 1) {
    h ^= name.charCodeAt(i);
    h = Math.imul(h, 0x01000193);
  }
  return h >>> 0;
}

/** The colour for `name`, as a CSS value. */
export function iconTint(name: string): string {
  const hue = hash(name) % 360;
  return `oklch(var(--icon-tint-l) var(--icon-tint-c) ${hue})`;
}
