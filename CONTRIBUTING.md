# Contributing to Auvyrix

Thanks for your interest. A few things are worth knowing before you open a pull request.

## Originality requirement

**Auvyrix is a clean-room project.** Do not contribute code, layouts, icons, skins, strings, or
any other asset derived from a proprietary player — decompiled, disassembled, or copied from a
closed-source application. This includes Poweramp, which inspired the category Auvyrix sits in but
shares no code with it.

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

Before pushing:

```sh
npm run check                                        # Svelte + TypeScript
cargo fmt --manifest-path src-tauri/Cargo.toml --all
cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings
cargo test  --manifest-path src-tauri/Cargo.toml --all-targets
```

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
