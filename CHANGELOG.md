# Changelog

The format is [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), versioning is [SemVer](https://semver.org/).

## [Unreleased]

### Added

- Consistency review of the design against the pragma_ecs 1.0.2 and pragma_core 1.1.0 APIs:
  exclusive steps for work that needs the whole world (#33), events updated once per frame
  (#34), the "upstream first" rule (#35) and `docs/integration.md` with every upstream
  requirement, the milestone it blocks and its fallback.
- `docs/performance.md` (targets and methodology), `SECURITY.md`, Dependabot, an issue template
  configuration.

### Changed

- The render stage is a list of render tasks, not a schedule: it never reads the world, which
  is what pipelined frames need (#11, #14).
- Quarantine and app states disable systems through a per-system enable flag instead of
  rebuilding schedules, which would break the edges other systems name (#16, #25).
- Transform propagation is an exclusive step that starts from changed entities, not from roots,
  so a moved child under a static root is propagated (#21); `Parent`/`Children` have no public
  constructors.
- Module contexts are concrete types, since generic system registration cannot go through
  `dyn` (#9).
- `Strict` fixed step ignores `max_delta` and carries its backlog (#12, #13).
- Machine-local supervisor decisions and async results are recorded in `FrameInput`; results are
  no longer applied in request order, which let one slow load stall the rest (#28).
- The hang monitor uses the wall clock and covers module callbacks; a hung `stop` ends the
  process after `stop_timeout_fatal` instead of being "skipped" (#18, #32).
- The panic hook is process-wide and off in `TestApp`; files live under `data_dir` (#20).
- Integration modules use the components' own ECS bridges where they exist and are versioned
  outside the lockstep (#4, #8).
- The roadmap's dependencies on other repositories are stated as they are.
- Requirement E4 corrected: `Changed<T>` already works across runs through a kept `Query`; what
  pragma_ecs lacks is despawn detection, needed to detach the children of a plainly despawned
  parent. Upstream requirements are tracked as issues (`docs/integration.md` §4).

## [0.0.1] - 2026-12-09

The repository foundation and the design (M0).

### Added

- Workspace: `pragma_runtime_core` (layer 0); `pragma_runtime_app`, `pragma_runtime_transform`
  (layer 1); `pragma_runtime_scene` (layer 2); `pragma_runtime_test` (layer 3); the
  `pragma_runtime` facade with the features `transform` and `scene` (layer 4). Edition 2024,
  toolchain 1.99.0, MSRV 1.88, the ecosystem's lints.
- `RuntimeError`, converting from `pragma_core`'s `BaseError` and `pragma_ecs`'s `EcsError`;
  `pragma_core` 1.1 and `pragma_ecs` 1.0 re-exported.
- `deny.toml` (with SDL2, GLFW, `backtrace-sys` and Lua bindings banned), `layers.toml`,
  `tools/audit_workspace.py`; CI on Windows and Linux (fmt, clippy, tests, docs, each facade
  feature, MSRV, cargo-deny, the audit).
- Design: `docs/architecture.md`, `docs/fault-tolerance.md`, `docs/roadmap.md`, decisions #1–#32.
