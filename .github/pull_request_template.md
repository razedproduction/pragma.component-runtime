## What and why

<!-- Briefly: what changes and which roadmap milestone / task it closes. -->

## Checklist

- [ ] `cargo fmt`, `clippy -D warnings`, `cargo test` pass locally
- [ ] `python tools/audit_workspace.py .` is clean
- [ ] New public items are documented, with a doctest example
- [ ] Tests: unit / property tests for invariants; a `TestApp` run for frame behavior; equal world hashes on 1 and N workers
- [ ] Faults: every new failure path is a typed error or a reported fault with a fault-injection test (`docs/fault-tolerance.md`)
- [ ] No heap allocation added to the steady-state frame; no clock reads outside `Clock` (time comes from `FrameTime`)
- [ ] No `unsafe` (`#![forbid(unsafe_code)]`, DECISIONS #6)
- [ ] A new dependency or exception is recorded in `DECISIONS.md`
- [ ] `CHANGELOG.md` is updated (for notable changes)
