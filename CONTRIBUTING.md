# Contributing to Auvyrix

Thanks for your interest. A few things are worth knowing before you open a pull request.

## Originality requirement

**Auvyrix is a clean-room project.** Do not contribute code, layouts, icons, skins, strings, or
any other asset derived from a proprietary player — decompiled, disassembled, or copied from a
closed-source application. This includes any proprietary player in the category Auvyrix sits in,
with which it shares no code.

Contributions must be your own work, or come from a source whose licence is compatible with
GPL-3.0-or-later. If you have read decompiled output of a proprietary player, please do not
contribute to the corresponding area of Auvyrix. A single tainted contribution puts the whole
project at risk.

Reimplementing *behaviour* you have observed as a user is fine. Reproducing *expression* — code,
drawings, layout files — is not.

This applies to skins and themes in full. A skin must be original work or compatibly licensed; do
not port a skin, drawable set, icon set, or layout file from a proprietary player. The skins that
ship with Auvyrix are original designs — see [`docs/ui-skins.md`](docs/ui-skins.md).

## Development

```sh
npm install
npm run tauri dev
```

Requirements: Rust 1.85+, Node 20+, MSVC build tools with the Windows SDK.

### Troubleshooting: `LNK2019` / `LNK1120` with `anon.…llvm.…` symbols

If `npm run tauri dev` fails at link time with errors like
`unresolved external symbol anon.<hash>.<n>.llvm.<id>` (exit code 1120),
the source is fine — the incremental cache for `auvyrix_lib` is corrupt,
usually because a previous build was interrupted (Ctrl-C) mid-compile
(rust-lang/rust#86049). Cargo considers the half-written rlib fresh, so
re-running the build alone never fixes it. Clean just this crate and
rebuild:

```sh
cargo clean --manifest-path src-tauri/Cargo.toml -p auvyrix
npm run tauri dev
```

`tools/clean-caches.bat` does a full clean of every cache if a targeted
one is not enough. Avoid interrupting `cargo`/`tauri dev` while it is
compiling; let a rebuild finish before stopping it.

### Changing what the tag reader reads: bump `TAG_REV`

The scanner skips any file whose size and mtime still match the database — correctly, for a
file nobody edited. But that also means a fix to `src-tauri/src/library/tags.rs` has *no effect*
on an already-indexed library: the rows keep whatever the old reader found (this shipped once:
40% of a real library kept a NULL year the fixed reader could read, with the new code in place).

So: if your change makes `tags.rs` extract a field it previously missed or misread, increment
`TAG_REV` in `tags.rs` in the same commit. Rows are stamped with the revision that wrote them
(schema v4, `tag_rev` column, default 0 for pre-v4 rows), and the scanner re-reads any row
stamped behind the current revision on the next scan — once, then it goes quiet. No schema
migration is needed for a pure re-read; a migration is only for when the stored shape itself
changes. Add or update a test that asserts a behind-revision row is re-read, the same way
`db.rs`'s v4 migration test pins the stamp.

### Adding a language

1. Copy `src/lib/i18n/en-US.json` to a file named after the language's tag, such as `ceb.json`, and
   translate the values. Leave the keys and anything in `{braces}` as they are. A key ending in
   `_one` or `_other` is the same sentence for one thing and for several.
2. Add the tag to `LanguageId` in `src/lib/ipc.ts`, and the file to `messages` and `LANGUAGES` in
   `src/lib/i18n/index.svelte.ts`. Name the language in itself.
3. Add it to `LanguageId` in `src-tauri/src/settings.rs`, and its tray labels in
   `src-tauri/src/os/tray.rs`.

`npm run check` and the Rust compiler point at whatever is still missing. Neither can tell whether a
sentence is right or fits, so look at the app in the new language at its smallest size. Write the
translation yourself: strings from another player are not ours to use, in any language.

### Adding, removing or updating a dependency

Run `npm run credits` and commit what it changes. It rewrites the list behind Settings → General →
Credits, which is where Auvyrix gives each library's licence. The licence must be
compatible with GPL-3.0-or-later.

Before pushing:

```sh
npm run check                                        # Svelte + TypeScript
npm run build                                        # frontend production build
cargo fmt --manifest-path src-tauri/Cargo.toml --all -- --check
cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings
cargo test  --manifest-path src-tauri/Cargo.toml --all-targets
```

CI runs the same set on `windows-latest` (`.github/workflows/ci.yml`) — a failure
there is a failure here, so reproduce it locally with exactly these commands.

## The audio path is special

Code that runs on the output callback has hard rules, because breaking them produces audible
dropouts on users' machines rather than a test failure:

- **No heap allocation.** No `Vec::push`, no `format!`, no `Box`, no collection growth.
- **No locks.** No `Mutex`, no `RwLock`. Use the lock-free ring buffer or atomics.
- **No syscalls.** No file or network I/O, no logging.

Allocate everything up front on the engine thread. `audio/alloc_audit.rs` installs a counting
global allocator in test builds and fails the suite if the callback path touches the heap at all,
allocation or free. Do not disable it: the fix is always to hoist the allocation onto the engine
thread, which may allocate freely.

## Style

- Rust: `rustfmt` defaults plus `rustfmt.toml`; clippy must be clean at `-D warnings`.
- Svelte/TS: 2-space indent, runes (`$state`/`$derived`) over stores, no `any`.
- CSS: use the tokens in `src/lib/styles/tokens.css`. Do not hard-code colours.
- Animate `transform` and `opacity` only; anything else drops frames in the webview.

## Commits

Conventional-ish prefixes are appreciated (`feat:`, `fix:`, `perf:`, `docs:`, `refactor:`).
