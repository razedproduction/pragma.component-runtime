# Changelog

The format is [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), versioning is [SemVer](https://semver.org/).

## [Unreleased]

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
