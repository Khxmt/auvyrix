/* Original Auvyrix icon set. 24x24 grid, 1.75px stroke unless `fill` is set.
   Transport glyphs are filled for optical weight against stroked UI icons. */

export interface IconDef {
  /** One or more SVG path `d` strings. */
  d: string[];
  /** Filled rather than stroked. */
  fill?: boolean;
  /** Extra primitive elements that are awkward as paths. */
  circles?: { cx: number; cy: number; r: number; fill?: boolean }[];
}

export const icons = {
  // --- transport ---
  play: { d: ['M8 5.2 19.2 12 8 18.8Z'], fill: true },
  pause: { d: ['M8.5 5h2.6v14H8.5Z', 'M12.9 5h2.6v14h-2.6Z'], fill: true },
  stop: { d: ['M6.5 6.5h11v11h-11Z'], fill: true },
  prev: { d: ['M6.5 5.4h2.3v13.2H6.5Z', 'M19 5.4v13.2L9.8 12Z'], fill: true },
  next: { d: ['M15.2 5.4h2.3v13.2h-2.3Z', 'M5 5.4 14.2 12 5 18.6Z'], fill: true },
  shuffle: {
    d: [
      'M3 7h2.8c1 0 1.9.45 2.5 1.23l5.4 7.04A3.2 3.2 0 0 0 16.2 17H21',
      'M3 17h2.8c1 0 1.9-.45 2.5-1.23l5.4-7.04A3.2 3.2 0 0 1 16.2 7H21',
      'M18.3 4.2 21 7l-2.7 2.8',
      'M18.3 14.2 21 17l-2.7 2.8'
    ]
  },
  repeat: {
    d: [
      'M4 10.5V9a3 3 0 0 1 3-3h10.5',
      'M15 3.2 18.3 6 15 8.8',
      'M20 13.5V15a3 3 0 0 1-3 3H6.5',
      'M9 15.2 5.7 18 9 20.8'
    ]
  },
  repeatOne: {
    d: [
      'M4 10.5V9a3 3 0 0 1 3-3h10.5',
      'M15 3.2 18.3 6 15 8.8',
      'M20 13.5V15a3 3 0 0 1-3 3H6.5',
      'M9 15.2 5.7 18 9 20.8',
      'M11.4 10.6 12.8 9.7v4.6'
    ]
  },

  // --- audio ---
  volume: {
    d: [
      'M4 9.4h3.1L11.4 5.8v12.4L7.1 14.6H4Z',
      'M15 9.6a3.6 3.6 0 0 1 0 4.8',
      'M17.7 7a7.3 7.3 0 0 1 0 10'
    ]
  },
  volumeMute: {
    d: ['M4 9.4h3.1L11.4 5.8v12.4L7.1 14.6H4Z', 'M15.4 9.8 20.4 14.2', 'M20.4 9.8 15.4 14.2']
  },
  equalizer: {
    d: ['M7 4v5.2', 'M7 14.8V20', 'M12 4v2.2', 'M12 11.8V20', 'M17 4v8.2', 'M17 17.8V20'],
    circles: [
      { cx: 7, cy: 12, r: 2.6 },
      { cx: 12, cy: 9, r: 2.6 },
      { cx: 17, cy: 15, r: 2.6 }
    ]
  },
  settings: {
    d: ['M4 7h4.2', 'M13.8 7H20', 'M4 17h8.2', 'M17.8 17H20', 'M4 12h2.2', 'M11.8 12H20'],
    circles: [
      { cx: 11, cy: 7, r: 2.6 },
      { cx: 15, cy: 17, r: 2.6 },
      { cx: 9, cy: 12, r: 2.6 }
    ]
  },
  waveform: {
    d: ['M3 12h2', 'M7.5 8v8', 'M12 4.5v15', 'M16.5 8v8', 'M21 12h-2']
  },
  /** The brand mark: one pulse crossing a flat line.
   *
   *  A single open polyline rather than the bars of `waveform`, so that it
   *  still reads as one gesture at 16px in the title bar and carries a colour
   *  across the whole glyph when `PulseMark` lights it. Drawn flat at both
   *  ends and symmetric about y=12, which is what lets it sit on a text
   *  baseline beside the wordmark without optical alignment. */
  pulse: {
    d: ['M1.6 12H6.2L8 8.2 10 14 11.9 3.9 13.8 19.8 15.6 9.6 17.1 15.1 18.8 8.4 20.3 12H22.4']
  },
  /** Language and region: a globe with one meridian and two parallels. */
  globe: {
    d: [
      'M12 3.4c2.5 2.4 3.8 5.3 3.8 8.6s-1.3 6.2-3.8 8.6c-2.5-2.4-3.8-5.3-3.8-8.6S9.5 5.8 12 3.4Z',
      'M4.2 9h15.6',
      'M4.2 15h15.6'
    ],
    circles: [{ cx: 12, cy: 12, r: 8.6 }]
  },
  /** Keyboard shortcuts: a board, four keys and a space bar. */
  keyboard: {
    d: [
      'M4.5 6.5h15a1.5 1.5 0 0 1 1.5 1.5v8a1.5 1.5 0 0 1-1.5 1.5h-15A1.5 1.5 0 0 1 3 16V8a1.5 1.5 0 0 1 1.5-1.5Z',
      'M6.8 10.4h.4',
      'M10.2 10.4h.4',
      'M13.6 10.4h.4',
      'M17 10.4h.4',
      'M8.5 14h7'
    ]
  },
  /** Look and Feel: a palette with its thumb hole and four wells. */
  palette: {
    d: [
      'M12 3.3a8.7 8.7 0 1 0 0 17.4c1.05 0 1.9-.85 1.9-1.9 0-.5-.2-.95-.52-1.28a1.8 1.8 0 0 1 1.28-3.07h2.04A4.6 4.6 0 0 0 20.7 9.7C19.9 6 16.3 3.3 12 3.3Z'
    ],
    circles: [
      { cx: 7.5, cy: 12.2, r: 1.15, fill: true },
      { cx: 9.3, cy: 7.9, r: 1.15, fill: true },
      { cx: 14.2, cy: 7.6, r: 1.15, fill: true },
      { cx: 17.4, cy: 11, r: 1.15, fill: true }
    ]
  },
  /** Audio: a cabinet with a woofer and a tweeter. */
  speaker: {
    d: ['M6.2 3.6h11.6a1.6 1.6 0 0 1 1.6 1.6v13.6a1.6 1.6 0 0 1-1.6 1.6H6.2a1.6 1.6 0 0 1-1.6-1.6V5.2a1.6 1.6 0 0 1 1.6-1.6Z'],
    circles: [
      { cx: 12, cy: 14.6, r: 3.3 },
      { cx: 12, cy: 7.6, r: 1.3 }
    ]
  },
  /** Sound: the panel's own knob — a dial inside its gauge, open at the
   *  bottom, with the pointer turned a little past centre. */
  dial: {
    d: ['M5.5 18.5A9.2 9.2 0 1 1 18.5 18.5', 'M12.7 11.1 14.2 9.2'],
    circles: [{ cx: 12, cy: 12, r: 5 }]
  },

  // --- library ---
  search: { d: ['M20 20l-3.6-3.6'], circles: [{ cx: 11, cy: 11, r: 6.4 }] },
  folder: { d: ['M3.5 7.2a1.7 1.7 0 0 1 1.7-1.7h3.3l2 2.4h8.3a1.7 1.7 0 0 1 1.7 1.7v7.9a1.7 1.7 0 0 1-1.7 1.7H5.2a1.7 1.7 0 0 1-1.7-1.7Z'] },
  album: {
    d: [],
    circles: [
      { cx: 12, cy: 12, r: 8.2 },
      { cx: 12, cy: 12, r: 4.7 },
      { cx: 12, cy: 12, r: 1.4, fill: true }
    ]
  },
  // A shelf of spines, one of them leaning. Reads as a collection at 19px,
  // where a stack of discs reads as one disc.
  library: {
    d: ['M4 5.2h3v13.6H4Z', 'M8.6 5.2h3v13.6h-3Z', 'M14.3 6.1 17.2 5.4l3 13.2-2.9.7Z']
  },
  artist: {
    d: ['M12 3.8a3 3 0 0 1 3 3v4.4a3 3 0 1 1-6 0V6.8a3 3 0 0 1 3-3Z', 'M6 11a6 6 0 0 0 12 0', 'M12 17.2V20.5', 'M8.8 20.5h6.4']
  },
  // A guitar, laid on the diagonal so the neck gets the length it needs. The
  // sound hole is filled: as a ring it touches the waist at 19px and the body
  // closes up.
  genre: {
    d: [
      'M3.5 20.5C5.41 22.41 7.81 22.83 9.58 21.07C11 19.65 9.79 18.17 10.92 17.04C11.7 16.26 12.41 16.54 13.12 15.83C14.18 14.77 13.47 13.08 12.2 11.8C10.92 10.53 9.23 9.82 8.17 10.88C7.46 11.59 7.74 12.3 6.96 13.08C5.83 14.21 4.35 13 2.93 14.42C1.17 16.19 1.59 18.59 3.5 20.5Z',
      'M12.2 11.8 19.9 4.1',
      'M15.87 5.44 18.56 8.13',
      'M18 3.32 20.68 6',
      'M4.84 17.04 6.96 19.16'
    ],
    circles: [{ cx: 9.16, cy: 14.84, r: 1.3, fill: true }]
  },
  playlist: { d: ['M4 7h11', 'M4 12h11', 'M4 17h6'], circles: [{ cx: 17.8, cy: 16.4, r: 2.6 }] },
  queue: { d: ['M4 7h16', 'M4 12h16', 'M4 17h10', 'M17.5 14.5v5', 'M15 17h5'] },
  track: { d: ['M9 18V5.6l9-1.8v12.4'], circles: [{ cx: 6.6, cy: 18, r: 2.6 }, { cx: 15.6, cy: 16.2, r: 2.6 }] },
  // Lines of verse with a note at the foot of them: the text is what reads
  // as lyrics at 19px, the note says why it is here.
  lyrics: {
    d: ['M3.5 6h11', 'M3.5 10.2h11', 'M3.5 14.4h6', 'M17.6 20.2v-8.4', 'M17.6 11.8c1.4.3 2.3 1.1 2.7 2.2'],
    circles: [{ cx: 15.3, cy: 20.2, r: 2.3 }]
  },

  // --- streaming ---
  // A compass: a dial and its needle, turned off north.
  discover: {
    d: ['M15.6 8.4 13.6 13.6 8.4 15.6 10.4 10.4Z'],
    circles: [{ cx: 12, cy: 12, r: 8.4 }]
  },
  radio: {
    d: ['M6.3 8.6a7 7 0 0 0 0 9.6', 'M17.7 8.6a7 7 0 0 1 0 9.6', 'M9 11.2a3.3 3.3 0 0 0 0 4.4', 'M15 11.2a3.3 3.3 0 0 1 0 4.4', 'M16.5 3.4 9.5 7'],
    circles: [{ cx: 12, cy: 13.4, r: 1.6, fill: true }]
  },
  podcast: {
    d: ['M4.5 19.5a4 4 0 0 1 3.4-6.1', 'M19.5 19.5a4 4 0 0 0-3.4-6.1', 'M3 11a9 9 0 0 1 18 0'],
    circles: [{ cx: 12, cy: 17.5, r: 2.6 }]
  },
  server: {
    d: ['M4 5.5h16v5H4Z', 'M4 13.5h16v5H4Z', 'M14.6 8h2.6', 'M14.6 16h2.6'],
    circles: [
      { cx: 7.2, cy: 8, r: 1, fill: true },
      { cx: 7.2, cy: 16, r: 1, fill: true }
    ]
  },
  network: {
    d: ['M12 14.5V9.5', 'M4.2 18.5h4.6v2.6H4.2Z', 'M15.2 18.5h4.6v2.6h-4.6Z', 'M6.5 18.5v-2.2h11v2.2'],
    circles: [{ cx: 12, cy: 6, r: 3.2 }]
  },

  // --- actions ---
  // An arrow coming down into an open tray.
  download: { d: ['M12 4.2v10.4', 'M7.6 10.4 12 14.8 16.4 10.4', 'M4.6 15.8v2.6a1.4 1.4 0 0 0 1.4 1.4h12a1.4 1.4 0 0 0 1.4-1.4v-2.6'] },
  heart: { d: ['M12 19.6 4.9 12.7a4.3 4.3 0 0 1 6.1-6.1l1 1 1-1a4.3 4.3 0 1 1 6.1 6.1Z'] },
  warning: { d: ['M12 4.2 21 19.2H3Z', 'M12 9.6v4.8', 'M12 17h.01'] },
  info: {
    d: ['M12 11v5.5'],
    circles: [
      { cx: 12, cy: 7.7, r: 1.15, fill: true },
      { cx: 12, cy: 12, r: 9 }
    ]
  },
  plus: { d: ['M12 5v14', 'M5 12h14'] },
  close: { d: ['M6 6 18 18', 'M18 6 6 18'] },
  check: { d: ['M4.5 12.5 9.5 17.5 19.5 7'] },

  // A porthole with one cycle of a wave across it: a picture made from sound.
  visualizer: {
    d: ['M6.4 12c1.5-5 3.7-5 5.6 0s4.1 5 5.6 0'],
    circles: [{ cx: 12, cy: 12, r: 9 }]
  },

  // --- view modes ---
  list: { d: ['M4 6.5h16', 'M4 12h16', 'M4 17.5h16'] },
  grid: {
    d: ['M4.5 4.5h6v6h-6Z', 'M13.5 4.5h6v6h-6Z', 'M4.5 13.5h6v6h-6Z', 'M13.5 13.5h6v6h-6Z']
  },
  chevronLeft: { d: ['M14.5 5.5 8 12l6.5 6.5'] },
  chevronRight: { d: ['M9.5 5.5 16 12l-6.5 6.5'] },
  chevronDown: { d: ['M5.5 9.5 12 16l6.5-6.5'] },
  more: {
    d: [],
    circles: [
      { cx: 12, cy: 5.5, r: 1.7, fill: true },
      { cx: 12, cy: 12, r: 1.7, fill: true },
      { cx: 12, cy: 18.5, r: 1.7, fill: true }
    ]
  },

  // --- window chrome (10px optical grid, drawn on 24 for consistency) ---
  winMinimize: { d: ['M5 12h14'] },
  winMaximize: { d: ['M5.5 5.5h13v13h-13Z'] },
  winRestore: { d: ['M8 8V5.5h10.5V16H16', 'M5.5 8H16v10.5H5.5Z'] },
  winClose: { d: ['M6.5 6.5 17.5 17.5', 'M17.5 6.5 6.5 17.5'] },
  // A window with a smaller one nested in its lower-right corner: shrink to the
  // mini player. The inner square shares that corner rather than floating
  // inside, which is what keeps it from reading as four cells of a grid at
  // 16px, and what distinguishes it from `winRestore`'s two offset squares.
  winMini: { d: ['M4.5 5.5h15v13h-15Z', 'M12.5 12h7v6.5h-7Z'] },
  // The mini player's own control, the same idea reversed: the small window
  // with a diagonal leaving it for the far corner — back to full size.
  winExpand: { d: ['M10.5 13h8.5v6h-8.5Z', 'M5 11.5V5h6.5', 'M5 5l7 7'] },

  // --- library maintenance ---
  // Two sheets, the front one offset off the back: the shape "more than one
  // copy of this" takes in every file manager, drawn at this set's weight so
  // it sits beside `track` without reading as a different family.
  copies: { d: ['M8.5 3.5h8a2 2 0 0 1 2 2v8', 'M5.5 7.5h8a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2h-8a2 2 0 0 1-2-2v-9a2 2 0 0 1 2-2Z'] },
  // A bin with its lid and handle. Stroked, no ribs: at 14px the ribs close
  // up into a grey block and the glyph stops reading as a bin at all.
  trash: {
    d: [
      'M4 6.6h16',
      'M9.6 6.6V4.9a1.4 1.4 0 0 1 1.4-1.4h2a1.4 1.4 0 0 1 1.4 1.4v1.7',
      'M6.4 6.6l.9 12.1a1.9 1.9 0 0 0 1.9 1.8h5.6a1.9 1.9 0 0 0 1.9-1.8l.9-12.1'
    ]
  }
} satisfies Record<string, IconDef>;

export type IconName = keyof typeof icons;
