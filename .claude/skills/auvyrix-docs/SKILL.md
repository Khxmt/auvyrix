---
name: auvyrix-docs
description: Write or update Auvyrix documentation — README.md, docs/architecture.md, docs/roadmap.md, CONTRIBUTING.md, rustdoc and TSDoc comments, commit messages and PR descriptions. Use when a phase's status changes, when a new module or subsystem needs documenting, when the module map or feature lists drift from the code, or when asked to document or explain a part of the project. Keeps the project's voice and keeps its claims honest.
---

# Auvyrix docs

## Where things live

| File | Holds | Must stay true to |
|---|---|---|
| `README.md` | what it is, status table, planned features, build instructions | the roadmap's phase states |
| `docs/architecture.md` | shape, threading model, output backends, bit-perfect conditions, module map, testing | the actual module tree |
| `docs/roadmap.md` | phases 0–8 with "done when" criteria, and explicit out-of-scope | reality — don't tick a phase early |
| `docs/ipc.md` | command surface, events, and the rules for adding to either | `commands/mod.rs`, `lib.rs` handler list, `src/lib/ipc.ts` |
| `docs/settings.md` | settings file shape, defaults, versioning | `src-tauri/src/settings.rs` |
| `docs/ui-skins.md` | the six appearance axes, the skin token contract | `tokens.css`, the skin sheets, `settings.rs` enums |
| `CONTRIBUTING.md` | clean-room requirement, dev setup, audio-path rules, style, commits | the real check commands |
| Code comments | why, not what | the code next to them |

The README status table and the roadmap phase headings describe the same thing in two
places. Change one, change the other in the same commit. Same for the module map in
`architecture.md` versus `src-tauri/src/` — mark planned modules as planned (the map already
distinguishes them) rather than listing them as if they exist.

## Voice

Plain, specific, a little dry. State the constraint and the reason, then stop. The existing
docs are the reference — match them:

> "A heap allocation inside a WASAPI exclusive render callback can stall past the device
> period and underrun the DAC, which the listener hears as a click or dropout. It is not a
> theoretical concern; it is the most common way real projects break exclusive-mode
> playback."

That's the register: concrete mechanism, concrete consequence, no hedging and no hype. Avoid
marketing adjectives ("blazing", "seamless", "powerful"), avoid emoji outside the roadmap's
phase tick, and prefer a table or a diagram to a paragraph when the content is structured.

Diagrams are hand-drawn ASCII in fenced blocks, as in `architecture.md`. Keep them under
100 columns.

## Honesty rules

These are non-negotiable, because the project's credibility rests on them:

- **Never overclaim bit-perfect.** Exclusive mode alone is not bit-perfect. Any mention
  restates or links the four conditions in `architecture.md`: exclusive engaged, DSP fully
  bypassed, device accepted the exact source rate and depth, and volume at unity.
- **Never mark a phase done early.** A phase is done when its "done when" line is true. If
  half of it works, say which half.
- **Keep the unsupported list accurate.** DSD/DSF, WavPack, APE and Musepack (no decoder in
  the current backend) and ASIO (SDK can't be redistributed with an open-source build) are
  explicitly out of scope. Don't quietly drop them from the README when someone asks.
- **Keep the clean-room disclaimer intact.** The README states that Auvyrix shares no code,
  assets or resources with Poweramp or any other proprietary player, and is not affiliated
  with or endorsed by Max MP. Never weaken or remove that, and never document a feature as
  "like Poweramp's X" in a way that implies derivation. See auvyrix-audit for the provenance
  rules.
- Build-time warnings stay (first build 15–30 minutes, and why). Users hit them.

## Code comments

Comment **why**, not what. The codebase's own standard, worth matching:

- Module-level `//!` docs explain the module's job and its invariants — see
  `audio/ring.rs` (the two invariants) and `audio/output/mod.rs` (the thread-affinity note).
- Non-obvious decisions carry their reason inline: why Vite binds `127.0.0.1` explicitly, why
  the dev profile optimizes dependencies, why `use_small_heuristics = "Max"`. Without the
  reason, the next person "fixes" it.
- Every `unsafe` block carries a `// SAFETY:` comment stating the invariant that makes it
  sound. If you change the code, update the comment — a stale SAFETY comment is worse than
  none.
- Public Rust items get `///` docs. Units and ranges are documented explicitly ("Seconds.",
  "Normalised 0..1.", "24 significant bits in 32 bits of storage").
- TS interfaces document field semantics, especially where a value is nullable or has a
  sentinel (`bitDepth` is 0 for lossy formats; `artwork` is null when the track has none).
- Phase-0 placeholders say so, with what replaces them ("phase 1 replaces the setters with
  Tauri events pushed from the engine at ~60Hz").

## Commits and PRs

Conventional-ish prefixes: `feat:`, `fix:`, `perf:`, `docs:`, `refactor:`. Subject in the
imperative, under ~72 characters. The body explains why, and names any invariant the change
touches.

Branch off `main` (the repo's default branch for PRs) and run the full pre-push set from
`CONTRIBUTING.md` first. Commit or push only when the user asks.
