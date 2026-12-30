## Summary

What changed, and why.

## Checklist

- [ ] Original work, or compatibly licensed — nothing derived from a proprietary player (see CONTRIBUTING.md)
- [ ] `npm run check` and `npm run build` pass
- [ ] `cargo fmt --check`, `cargo clippy -- -D warnings`, and `cargo test` pass
- [ ] No allocation, locks, syscalls, or logging added on the audio output callback
- [ ] Docs updated where behaviour changed (`README.md`, `docs/`, `RELEASE_NOTES.md`)
- [ ] Bit-perfect is only claimed when all four conditions hold (see `docs/architecture.md`)

## Verification

Commands run and their results. Name anything skipped, and anything that needs real
audio hardware to verify.
