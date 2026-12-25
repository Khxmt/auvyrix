/** Lists every library that ships in Auvyrix, with its licence, for the Credits
 *  page: writes `src/lib/credits/libraries.json`.
 *
 *  Run it after changing a dependency (`npm run credits`), with the crates and
 *  packages downloaded. `--check` writes nothing and fails if the file is stale.
 *
 *  What ships is asked for rather than kept by hand: Cargo names the crates
 *  linked into the program, Vite the packages left in the bundle. Build tools
 *  are in neither, so they are not listed.
 *
 *  Nothing is guessed. A library without a licence text fails the run, and is
 *  given one from its own repository in `tools/licenses/`. */

import { execFileSync } from 'node:child_process';
import { existsSync, readdirSync, readFileSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { build } from 'vite';

const root = resolve(import.meta.dirname, '..');
const out = resolve(root, 'src/lib/credits/libraries.json');
const manifest = resolve(root, 'src-tauri/Cargo.toml');
const target = 'x86_64-pc-windows-msvc';

/** Libraries whose package leaves the licence file out: whose text to use. */
const BORROWED = {
  'alloc-stdlib': 'crate:alloc-no-stdlib',
  dasp_sample: 'dasp_sample.txt',
  'ecma-proposal-math-extensions': 'ecma-proposal-math-extensions.txt',
  lofty: 'lofty.txt',
  ogg_pager: 'lofty.txt',
  'webview2-com': 'webview2-com.txt',
  'webview2-com-sys': 'webview2-com.txt'
};

/** Packages built into another package's file, where Vite cannot see them. */
const INSIDE = { butterchurn: ['@babel/runtime', 'ecma-proposal-math-extensions'] };

const LICENCE_FILE = /^(licen[cs]e|copying|copyright|notice|unlicense)/i;

/** How to tell a licence by its words, in the order a choice is made in. */
const CHOICES = [
  /Permission is hereby granted, free of charge/,
  /Redistribution and use in source and binary forms/
];

const tidy = (text) =>
  text.replace(/^\uFEFF/, '').replace(/\r\n?/g, '\n').replace(/[ \t]+$/gm, '').trim();
const read = (path) => tidy(readFileSync(path, 'utf8'));
const own = (file) => read(join(root, 'tools/licenses', file));

const cargo = (...args) =>
  execFileSync(
    'cargo',
    [...args, '--manifest-path', manifest, '--locked', '--offline'],
    { encoding: 'utf8', maxBuffer: 1 << 30 }
  );

/** The licence texts in a package's folder that apply to its use here. */
function textsIn(dir, licence) {
  const files = readdirSync(dir, { withFileTypes: true })
    .filter((f) => f.isFile() && LICENCE_FILE.test(f.name) && !f.name.endsWith('.spdx'))
    .map((f) => f.name)
    .sort();
  const all = files.map((name) => ({ name, text: read(join(dir, name)) }));

  // Offered under one licence or another, it is used under the first of
  // `CHOICES` it has. Notices stay, whichever that is.
  if (/\bOR\b|\//.test(licence) && !/\bAND\b/.test(licence)) {
    for (const wording of CHOICES) {
      const chosen = all.filter(({ text }) => wording.test(text));
      if (chosen.length > 0) {
        const notices = all.filter((f) => /^(notice|copyright)/i.test(f.name) && !chosen.includes(f));
        return [...chosen, ...notices].map(({ text }) => text);
      }
    }
  }
  return all.map(({ text }) => text);
}

function crates() {
  // `tree` for which crates: unlike `metadata` it can leave out build scripts,
  // tests and procedural macros, none of which are in the program.
  const shipped = new Set(
    cargo('tree', '-e', 'normal,no-proc-macro', '--target', target, '--prefix', 'none', '-f', '{p}')
      .split('\n')
      .map((line) => line.trim().split(' ').slice(0, 2).join(' '))
  );
  const { packages } = JSON.parse(
    cargo('metadata', '--format-version', '1', '--filter-platform', target)
  );
  return packages
    .filter((p) => p.source !== null && shipped.has(`${p.name} v${p.version}`))
    .map((p) => ({
      from: 'crate',
      name: p.name,
      version: p.version,
      license: p.license ?? '',
      dir: dirname(p.manifest_path)
    }));
}

async function packages() {
  const result = await build({
    root,
    configFile: resolve(root, 'vite.config.ts'),
    logLevel: 'error',
    build: { write: false }
  });
  const names = new Set();
  for (const { output } of [result].flat()) {
    for (const chunk of output) {
      for (const [id, module] of Object.entries(chunk.modules ?? {})) {
        const path = id.replaceAll('\\', '/').split('/node_modules/').at(-1);
        if (module.renderedLength === 0 || !id.includes('node_modules')) continue;
        names.add(path.split('/').slice(0, path.startsWith('@') ? 2 : 1).join('/'));
      }
    }
  }
  // The preset pack goes through `milkdrop-presets.mjs`, so its modules are
  // virtual ones and do not carry its name.
  names.add('butterchurn-presets');
  for (const [name, inside] of Object.entries(INSIDE)) {
    if (names.has(name)) for (const each of inside) names.add(each);
  }
  return [...names].map((name) => {
    const dir = resolve(root, 'node_modules', name);
    const { version, license } = JSON.parse(readFileSync(join(dir, 'package.json'), 'utf8'));
    return { from: 'npm', name, version, license, dir };
  });
}

/** What neither registry lists: it comes inside a crate, or with the compiler. */
function inside(found) {
  const sqlite = found.find((l) => l.name === 'libsqlite3-sys');
  if (!sqlite) throw new Error('libsqlite3-sys is gone: is SQLite still bundled?');
  const header = read(join(sqlite.dir, 'sqlite3/sqlite3.h'));
  const version = header.match(/#define SQLITE_VERSION\s+"([^"]+)"/)?.[1];
  const blessing = header.match(/\*\* (The author disclaims[\s\S]*?never taking more than you give\.)/)?.[1];
  if (!version || !blessing) throw new Error('could not read the header of SQLite');
  return [
    {
      from: 'project',
      name: 'sqlite',
      title: 'SQLite',
      version,
      license: 'Public domain',
      texts: [blessing.replace(/^\*\* ?/gm, '')]
    },
    {
      from: 'project',
      name: 'rust',
      title: 'Rust standard library',
      version: '',
      license: 'MIT OR Apache-2.0',
      texts: [own('rust.txt')]
    },
    {
      from: 'project',
      name: 'webview2',
      title: 'Microsoft WebView2 Loader',
      version: '',
      license: 'BSD-3-Clause',
      texts: [own('webview2-loader.txt')]
    }
  ];
}

const found = [...crates(), ...(await packages())];
const missing = [];
const texts = [];
const at = new Map();

/** Most libraries share a text with others, so each is kept once. */
function keep(text) {
  if (!at.has(text)) at.set(text, texts.push(text) - 1);
  return at.get(text);
}

for (const library of found) {
  const borrowed = BORROWED[library.name];
  library.texts = textsIn(library.dir, library.license);
  if (library.texts.length === 0 && borrowed?.startsWith('crate:')) {
    const other = found.find((l) => l.name === borrowed.slice('crate:'.length));
    library.texts = other ? textsIn(other.dir, other.license) : [];
  } else if (library.texts.length === 0 && borrowed) {
    library.texts = [own(borrowed)];
  }
  if (library.texts.length === 0 || !library.license) missing.push(library.name);
}
if (missing.length > 0) {
  console.error(`No licence text for: ${missing.join(', ')}. See BORROWED in this script.`);
  process.exit(1);
}

const key = (l) => (l.title ?? l.name).toLowerCase();
const libraries = [...found, ...inside(found)]
  .sort((a, b) => (key(a) < key(b) ? -1 : key(a) > key(b) ? 1 : a.version < b.version ? -1 : 1))
  .map(({ from, name, title, version, license, texts }) => ({
    from,
    name,
    title: title ?? name,
    version,
    license,
    texts: texts.map(keep)
  }));

// One library or text to a line, so a diff shows which changed.
const lines = (list) => list.map((item) => `    ${JSON.stringify(item)}`).join(',\n');
const json = `{\n  "libraries": [\n${lines(libraries)}\n  ],\n  "texts": [\n${lines(texts)}\n  ]\n}\n`;

if (process.argv.includes('--check')) {
  const current = existsSync(out) ? readFileSync(out, 'utf8').replace(/\r\n/g, '\n') : '';
  if (current !== json) {
    console.error('src/lib/credits/libraries.json is stale. Run: npm run credits');
    process.exit(1);
  }
  console.log(`${libraries.length} libraries, up to date`);
} else {
  writeFileSync(out, json);
  console.log(`${libraries.length} libraries, ${texts.length} texts, ${Math.round(json.length / 1024)} KB`);
}
