---
name: auvyrix-audit
description: Audit Auvyrix for the four things that can sink it — clean-room/licence provenance (no code, assets, strings or layout derived from Poweramp or any proprietary player), real-time safety on the audio callback, bit-perfect honesty, and the Tauri security surface (CSP, capabilities, asset scope). Use before a release or a sizeable merge, when reviewing a contribution whose origin is unclear, when anything near the audio callback or the DSP bypass path changes, or when asked to review/audit/check the project. Reports findings; does not refactor unless asked.
---

# Auvyrix audit

Four audits. Run the one the change calls for, or all four before a release. Report findings
with file:line and severity; fix only what you were asked to fix.

---

## 1. Clean-room and licence provenance — the project-ending one

Auvyrix is an **independent clean-room implementation**. A single tainted contribution puts
the whole project at risk. Reimplementing *behaviour* observed as a user is fine.
Reproducing *expression* — code, drawings, layout files, strings — is not.

**`Poweramp-build-1039-uni-src/` sits in the working tree.** It is decompiled third-party APK
source, gitignored, and **not part of this project**. Treat it as off-limits:

- Never read, quote, translate, port, or paraphrase anything from it into `src/`,
  `src-tauri/`, `tools/`, or the docs.
- Never cite it as the reason a thing is implemented a certain way, in code or in a commit.
- Never include it in a search whose results will inform an implementation. When grepping
  the project, exclude it — most tools won't, since it isn't in `.git`.
- If asked to "match Poweramp's X", implement the *behaviour* from a user-level description
  and say that's what you did.

Checks:

```sh
# It must stay ignored and uncommitted.
git check-ignore -v Poweramp-build-1039-uni-src/ *.apk
git ls-files | grep -iE 'poweramp|\.apk$'          # must be empty

# No leaked identifiers, package names, or asset names in shipped source.
grep -rniE 'poweramp|maxmp|com\.maxmpz' src/ src-tauri/src/ tools/ docs/ *.md \
  --include='*.rs' --include='*.ts' --include='*.svelte' --include='*.css' --include='*.py' --include='*.md'
```

Hits in `README.md` and `CONTRIBUTING.md` are expected and correct — those name Poweramp to
disclaim affiliation. Hits anywhere in source are findings.

Also verify:

- Every file in `src/lib/icons/paths.ts` and `src-tauri/icons/` is original and reproducible
  from `tools/gen_icons.py`. Icon path data is the easiest thing to accidentally copy.
- New dependencies are GPL-3.0-or-later compatible. MIT, Apache-2.0, BSD and MPL-2.0 are
  fine. Flag anything proprietary, CC-BY-NC, SSPL, BSL, or "source available" — and note
  that GPL-3.0 can consume Apache-2.0 but not the reverse, so a dependency's own licence
  must not forbid relicensing under GPL-3.0.
- No bundled ASIO SDK — it cannot be redistributed with an open-source build and is
  explicitly out of scope.
- `LICENSE` is GPL-3.0, and `Cargo.toml` / `package.json` both say
  `GPL-3.0-or-later`.

---

## 2. Real-time safety on the audio callback

Find every closure or function that runs on an output callback — in `shared.rs` the cpal
`build_output_stream` data callback, in the exclusive backend the render loop — and walk it
transitively. In that whole reachable set, these are defects:

| Looking for | Grep |
|---|---|
| allocation | `Vec::new`, `vec!`, `.push(`, `.collect(`, `format!`, `.to_string()`, `.to_vec()`, `Box::new`, `String::` |
| locks | `Mutex`, `RwLock`, `.lock()`, `.read()`, `.write()` on a lock, `parking_lot` |
| syscalls / blocking | `tracing::`, `println!`, `eprintln!`, `File`, `std::fs`, `thread::sleep`, channel `recv()` |
| panics | `unwrap()`, `expect(`, `assert`, slice indexing that can go out of range, integer division |

```sh
grep -rnE 'Mutex|RwLock|vec!|format!|to_string\(\)|Box::new|tracing::|unwrap\(\)' \
  src-tauri/src/audio/output/
```

A panic on the callback is as bad as an allocation — it unwinds into the driver. Prefer
`read_full` (silence-padded) over anything that can fail.

Then check the ring invariants still hold (see auvyrix-backend): single producer / single
consumer, handles not `Sync` and not `Clone`, `Acquire`/`Release` pairs intact, every
`unsafe` block's `// SAFETY:` comment still describing what the code actually does. A stale
SAFETY comment is a finding.

Confirm the panicking-allocator harness is still installed and still wraps the callback —
not `#[ignore]`d, not feature-gated off, not deleted.

---

## 3. Bit-perfect honesty

The claim is load-bearing for this project's credibility. Verify:

- `bitPerfect` in `src/lib/stores/player.svelte.ts` is written **only** from an engine event.
  Grep `src/` for any TS that computes it from exclusive-mode state or a format comparison.
- The engine reports it active only when all four conditions hold (see `architecture.md`):
  exclusive engaged, DSP chain fully bypassed (EQ, tone, ReplayGain, balance, resample —
  **all** of them), `IsFormatSupported` accepted the exact source rate and depth, and the
  volume is at unity. The shipped default is 75%, so the badge staying dark out of the box
  is the engine being honest, not a bug.
- No `F32` path can report bit-perfect. `SampleFormat::is_integer()` must gate it.
- Adding a DSP stage means adding it to the bypass check. A new stage that isn't in that
  check is a silent false "bit-perfect" — high severity.
- `can_be_bit_perfect()` on a sink is capability, not current status; nothing should treat
  it as status.
- README and docs don't overclaim: exclusive mode alone is not bit-perfect, and the
  "not supported" list (DSD/DSF, WavPack, APE, Musepack, ASIO) still matches reality.

---

## 4. Tauri security surface

- `tauri.conf.json` CSP: it's already broad on `img-src`/`media-src`/`connect-src` (`https:`,
  `http:`) for radio and artwork. Flag any widening beyond that, and any `unsafe-eval` or
  `unsafe-inline` in `script-src` — `style-src 'unsafe-inline'` is expected (Svelte scoped
  styles) and fine.
- `assetProtocol.scope` is `[]`. When the library lands it must be scoped to the user's
  configured music folders, never `["**"]`.
- `capabilities/default.json`: every permission should be one the UI actually uses. Flag
  `core:default` expansions, any `fs:`/`shell:`/`http:` permission added without a
  corresponding feature, and any capability applied to windows beyond `main`.
- Streaming sources handle untrusted network input (RSS, SSDP, Subsonic JSON, radio
  metadata). Check for: no unbounded reads into memory, no path traversal from remote
  filenames, no shell interpolation, size and timeout limits on fetches.
- Library scanner reads untrusted files: tag parsing must not trust declared lengths, and
  artwork must be size-capped before decode.
- No secrets, tokens, or absolute user paths committed. Subsonic credentials belong in OS
  credential storage, not a JSON file in the repo.

---

## Reporting

For each finding: `path:line` · severity (critical / high / medium / low) · what breaks in
concrete terms (which user hears what, which legal risk, which attacker input) · the smallest
fix. Lead with provenance and real-time findings — those two are the ones that don't show up
as a test failure.
