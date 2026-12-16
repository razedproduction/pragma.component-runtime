# Changelog

The format is [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), versioning is [SemVer](https://semver.org/).

## [Unreleased]

### Added

- Stable scene ids across deletion, save/load and play restore. Scene spawn, despawn and
  lookup helpers, Fresh and Preserve load modes, and a persisted allocation cursor (#53).

### Changed

- Add now assigns fresh ids on collision. Older readers cannot read scenes carrying
  an explicit allocation cursor.

## [0.4.0] - 2026-12-16

E4 of the editor slice and the rest of M4: scenes in a text and a binary encoding, snapshots
for play mode, migrations, prefabs, asynchronous loading, checkpoints, record and replay
(DECISIONS #51, #52).

### Added

- **`pragma_runtime_scene`**: `SceneData` / `SceneEntity` (entities with stable ids, components
  by stable name as reflected `Value`s, ordered child lists); the text encoding
  (`SceneData::to_text`, `from_text`, `from_text_with`, `ParseLimits`, `FORMAT_VERSION`) with
  `ParseError` carrying line and column; `capture`, `save_to_string`, `save_to_file` for the
  world or a selection (`Capture`, `with_descendants`); `instantiate`, `load_from_str`,
  `load_from_file` with `LoadMode::{Add, Replace}`, atomic, with entity references remapped,
  the hierarchy rebuilt through hierarchy commands, and `SceneWarning`s for unregistered and
  read-only components and dangling references; `SceneId` (`pragma.SceneId`),
  `assign_scene_ids`, `SceneModule`, `register_types`, `map_entities`, `all_entities`;
  `SceneError` and `ParseErrorKind` (`#[non_exhaustive]`).
- `Snapshot::capture` / `restore` of the registered state of a world for play mode, with
  `RestoreReport` (`respawned` old → new ids, `current`, `despawned`, `restored`): entities
  created during play are despawned, deleted ones come back with new ids and remapped references.
- Tests: text and world round trips (save → load → save is the same text), `proptest` over
  arbitrary values and random forests with references, error positions, decoder limits,
  atomic failed loads, snapshot after a simulation and with deleted entities.

- Type versions in scenes (`component name #2 value`), `TypeRegistry::add_migration` and
  `migrate`, `Value::path_mut`, `ReflectError::{NewerVersion, MissingMigration,
  InvalidMigration}`; components of unregistered types are kept (`OpaqueComponents`) and saved
  again.
- The binary encoding: `SceneData::to_binary`, `from_binary`, `from_binary_with`,
  `DecodeLimits`, `DecodeError`, `load_from_binary`; the `encodings` benchmark; proptest
  fuzzing of the decoder.
- Prefabs: `PrefabLibrary`, `PrefabInstance`, `Override`, `instantiate_with_prefabs`
  (`prefab` and `override` lines in the text), with cycle, depth and size limits.
- Asynchronous loading and the instantiation step: `SceneLoader` (blocking tasks of the
  `pragma_core` executor, limits), `ParsedScene`, `SceneQueue`, `SceneStep`, registered by
  `SceneModule` together with `Checkpoints`.
- Recovery checkpoints: `Checkpoints`, `CheckpointConfig`, `write_recovery_file`.
- Record and replay of `FrameInput`: `Recorder` (ring and file), `Recording`, `Replayer`,
  `FrameRecord`, `ReplayError`; `runtime_sim::run_with`; a recorded `runtime_sim` session
  replays to the same hashes on 1/2/4 workers.

### Changed

- Workspace version 0.4.0.
- `SceneEntity::components` holds `SceneComponent`s (name, version, value); `SceneEntity` has a
  `prefab` field. `instantiate` refuses prefab instances without a library.

## [0.3.0] - 2026-12-15

E3 of the editor slice: reflection (DECISIONS #50), the runtime's part of pragma.engine's
reflection ADR — one mechanism for the editor's inspector, the UI property grid, undo and
scenes.

### Added

- **`pragma_runtime_reflect`**: the `Reflect` trait and `#[derive(Reflect)]` (structs, tuple and
  unit structs, enums, generic types; type attributes `name`, `version`, `read_only`, `crate`;
  field attributes `skip`, `min`/`max`, `step`, `hidden`, `read_only`, `color`, `unit`,
  `label`, `tooltip`, doc comments as tooltips); `TypeInfo`, `TypeKind`, `PrimitiveKind`,
  `FieldInfo`, `VariantInfo`, `FieldMeta`; `Value`; `FieldPath`, `Segment` and `ReflectPath`
  (`path::<T>`, `path_mut::<T>`, `get_path`, `set_path` with ranges and read-only enforced,
  returning the old value, atomic); `TypeRegistry` (stable names, registration order,
  `register`, `register_component`, `get`, `get_by_id`, `get_of`, `iter`, `update` and
  `from_world` for the world resource) with component access by name (`components_of`,
  `reflect`, `reflect_mut`, `read_field`, `write_field`, `insert_component`,
  `remove_component`); `ReflectError` (`#[non_exhaustive]`), convertible into `RuntimeError`.
- `Reflect` for the primitives, `String`, `Entity`, `Vec<T>`, `Option<T>`, and the
  `pragma_math` `Vec2/3/4`, `DVec2/3/4`, `IVec2/3/4`, `UVec2/3/4`, `Quat`, `Mat3`, `Affine3`.
- `pragma_runtime_core::Name`, a human-readable entity name (`pragma.Name`).
- `Transform`, `GlobalTransform`, `Parent`, `Children` are `Reflect`; `register_types` and
  `TransformModule::build` register them (the last three read-only).
- The facade re-exports `reflect`; the prelude adds `Reflect`, `ReflectPath`, `TypeRegistry`,
  `Value`, `Name`.
- Tests: every derive shape and attribute, paths, metadata enforcement, atomic writes, the
  registry over a `World`; property tests of value round trips and path parsing.

### Changed

- Layers (DECISIONS #50): `pragma_runtime_transform` 1 → 2, `pragma_runtime_scene` 2 → 3,
  `pragma_runtime_test` 3 → 4, `pragma_runtime` 4 → 5; new `pragma_runtime_reflect` (1) and
  `pragma_runtime_reflect_derive` (0).
- `TransformModule::build` inserts the `TypeRegistry` resource if the world has none.

## [0.2.0] - 2026-12-14

E1 of the editor slice: the hierarchy part of M3, panics in every module callback caught (from
M2), the runner hook (from M6).

### Added

- **The transform hierarchy** (`pragma_runtime_transform`, DECISIONS #47): `Transform`,
  `GlobalTransform`, `Parent`, `Children` (no public constructors); the hierarchy commands
  `set_parent`, `remove_parent`, `despawn_recursive` (and `depth`) with `HierarchyError`
  (`Cycle`, `TooDeep` over `TransformConfig::max_depth`, `NoSuchEntity`), and the
  `HierarchyCommand` event for systems, applied by `HierarchyStep` at the end of every phase;
  `HierarchyEvent` (`Rejected`, `Detached`); `Propagation`, the parallel, iterative propagation
  from what changed, with the repair of plainly despawned parents; `TransformReport`;
  `TransformModule` (`"pragma.transform"`). The facade's prelude re-exports them with the
  `transform` feature.
- `pragma_math` 0.3 (from git, pinned, DECISIONS #47), re-exported as
  `pragma_runtime_transform::math`.
- **The runner hook** (DECISIONS #48): `FrameInput::events` (`ExternalEvents`), the runner's
  events of any type delivered into `Events<T>` before `First`; `ControlEvent::Suspend` /
  `Resume` with `Lifecycle::Suspended` and `SuspendPolicy` (`Pause`, `Run`; no render stage
  while suspended); `ControlEvent::Step(n)`, single fixed steps while paused, at most
  `max_steps_per_frame` per frame; `AppConfig::with_data_dir`, `App::set_data_dir`,
  `Runner::data_dir` and the `DataDir` resource; `FrameTime::suspended`, `FrameTime::stepped`,
  `RuntimeReport::dropped_events`.
- A panic in `Module::name`, `dependencies` or `criticality` is
  `RuntimeError::ModulePanicked` with the new `Callback::Describe`; each is read once at build.
- `pragma_runtime_test`: `TestApp` (frames on a manual clock with scripted input),
  `compare_workers`, `StableHasher`, `hash_transforms`, `TestError`.
- Tests: random hierarchy commands never build a cycle or break `Parent`/`Children`, rejected
  commands change nothing; propagation against a recursive oracle on 1 and 4 workers; the
  hierarchy in whole frames hashes the same on 1, 2 and 4 workers; the runner hook; the
  allocation test covers the hierarchy, runner events, suspend and steps;
  `benches/propagation.rs`.

### Changed

- Versions: each completed editor-slice step or milestone is the next minor release; the
  roadmap's table no longer fixes a version per milestone (DECISIONS #49).

## [0.1.0] - 2026-12-10

M1, the loop: the first item (E0) of the editor slice.

### Added

- **M1, the loop.** `pragma_runtime_core`: the `Module` trait with `Dependency`, `Criticality`,
  `ModuleId`, `ModuleState`; the contexts `BuildCx` (systems into phases with `SystemOrder`,
  exclusive steps, render tasks and render buffers), `StartCx`, `StopCx`; `call_module`, which
  catches panics in module callbacks; `Phase` and `PerPhase`; `Registry` and the system table;
  `ExclusiveStep`, `RenderTask`, `RenderInput`, `RenderOutcome`; `Clock`, `SystemClock`,
  `ManualClock`, `FrameTime`, `FixedTime`, `TimeControl`, `TimeConfig`, `OverrunPolicy`;
  `FrameInput`, `ControlEvent`, `AsyncResult`, `RequestId`, `AsyncResults`, `AppExit`;
  `RuntimeReport` with `FaultRecord`, `ModuleReport`, `ReportTotals`; new `RuntimeError`
  variants for the module graph, schedules, module callbacks, the lifecycle and the runtime's
  own allocations (DECISIONS #38).
- `pragma_runtime_app`: `App::builder` creates the pool, the executor and the world from
  `AppConfig`; `graph::module_order` validates the module graph (`InvalidName` →
  `DuplicateModule` → `MissingDependency` → `DependencyCycle`) and orders it by the smallest
  topological order by registration index; the frame loop with every phase on a `pragma_ecs`
  schedule built with the manual event update, exclusive steps, the sequential render stage and
  one `World::update_events` per frame (#34, #41); `start`/`stop` with reverse stop on an
  essential failure (#10, #40); `FixedStep` with `max_delta` and the `DropTime`, `SlowDown` and
  `Strict` policies (#39); the `Runner` hook and `HeadlessRunner`.
- The facade's `prelude`.
- `examples/runtime_sim`: five modules, six scenarios, a world hash after every frame on 1/2/N
  workers against golden histories; `--verify 1,2,4` runs in CI on Windows and Linux (#43).
- Tests: the module graph against a naive oracle, the accumulator against an exact rational
  oracle, every event read exactly once for 0..k fixed steps, a counting allocator over warm
  frames (zero allocations; the one test-only `unsafe`, #42), the lifecycle and the frame;
  `benches/frame.rs` (2.4 µs per frame with every phase, `docs/performance.md` §4).

- Consistency review of the design against the pragma_ecs 1.0.2 and pragma_core 1.1.0 APIs:
  exclusive steps for work that needs the whole world (#33), events updated once per frame
  (#34), the "upstream first" rule (#35) and `docs/integration.md` with every upstream
  requirement, the milestone it blocks and its fallback.
- `docs/performance.md` (targets and methodology), `SECURITY.md`, Dependabot, an issue template
  configuration.

### Changed

- `pragma_ecs` 1.1 (with E1: the manual event update and `World::update_events`), from
  crates.io (DECISIONS #46).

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
