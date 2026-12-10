# Contributing

## Before a PR

```bash
cargo fmt --all
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace --all-features
cargo doc --workspace --no-deps --all-features
python tools/audit_workspace.py .
cargo deny check
```

CI also runs, and you may want to locally when touching features or dependencies:

```bash
cargo hack clippy --workspace --each-feature --no-dev-deps -- -D warnings
cargo +1.88 test --workspace --all-features --all-targets   # MSRV
cargo run --release -p runtime_sim -- --verify 1,2,4         # the determinism suite (CI, both OSes)
cargo bench -p pragma_runtime_app --bench frame             # the runtime's own cost per frame
```

A change to the simulation's behaviour changes `examples/runtime_sim/golden.txt`: regenerate it
with `--bless` (for `--frames 300` and `--frames 30`) and say why in the PR. Fault injection and
the crash-path tests (M2), fuzzing, soak tests, the bench gate and semver checks (M8) join this
list in their milestones, with the same tools as pragma.core and pragma_ecs.

## Module contract

A new crate, module or integration module is considered done when it has:

1. **A place in a layer**: an entry in `layers.toml`, dependencies only on lower layers. A
   module depends on `pragma_runtime_core` for the `Module` trait, never on the app.
2. **A typed error**: a `#[non_exhaustive]` enum via `thiserror` (or `RuntimeError` variants), no
   `unwrap`/`expect`/`panic!`/indexing.
3. **A fault story**: every way it can fail is a typed error from `build`/`start`, or a `Fault`
   with a stable warning code; its `criticality` and `recover` are deliberate; each failure path
   has a fault-injection test (`docs/fault-tolerance.md` §5).
4. **Tests**: unit and property tests against a naive oracle; a `TestApp` run with equal world
   hashes on 1 and N workers.
5. **Documentation**: `//!` in `lib.rs` and an example on every public type; `missing_docs` is clean.
6. **A benchmark** (`criterion`) and **no allocation per steady-state frame**, if it runs every frame.

## Systems and modules

- Read time only from `FrameTime` / `FixedTime`; never from a clock.
- Prefer systems; use an exclusive step only for work that needs `&mut World` or access by
  `Entity`, and keep it coarse.
- Render tasks never read the world: everything they need is produced in `Extract`.
- Anything machine-dependent (time, completed I/O, decisions) enters through `FrameInput`.
- Change the hierarchy and spawn or despawn only through commands.
- Talk to other modules through components, events and command queues; no callbacks.
- Bound every queue you own; report overflow instead of growing in a frame.
- An integration module uses its component's ECS bridge where one exists and its public API
  otherwise; a missing capability is added in the component's repository first and listed in
  `docs/integration.md` (DECISIONS #35).

## `unsafe`

Forbidden everywhere (`#![forbid(unsafe_code)]`, DECISIONS #6). Allowing it anywhere needs a
decision record first; then the crate goes into `unsafe_allowed` in `layers.toml`, every file
gets a budget in `[unsafe_budget]`, every block a `// SAFETY:` comment.

## Dependencies

- Pure Rust only (`deny.toml`). Before adding one, run `cargo tree -e build -i cc` and the audit.
- The version goes only into `[workspace.dependencies]`; in the crate, `{ workspace = true }`.
- Reach `pragma_core` and `pragma_ecs` through `pragma_runtime_core::{pragma_core, pragma_ecs}`
  outside the core crate.
- A new dependency or an exception to the rules means a row in `DECISIONS.md`.

## Commits

[Conventional Commits](https://www.conventionalcommits.org/): `feat(app): ...`, `fix(transform): ...`,
`docs: ...`, `ci: ...`, `refactor(scene): ...`. A breaking change is `feat(app)!: ...` plus an
entry in `CHANGELOG.md`.

Notable changes go under `## [Unreleased]` in `CHANGELOG.md` in the same PR.
