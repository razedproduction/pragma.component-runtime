# pragma.component-runtime roadmap

The principle, as in pragma.core, pragma_ecs and the other components: **a vertical slice before
breadth**. From M1 on, a headless example (`runtime_sim`) runs whole frames of a small game
through modules on a manual clock with a per-frame world hash, and every later milestone is
verified on it; from M2 it also runs with faults injected; from M6 it has a windowed variant
through the integration modules.

Legend: ✅ done · 🚧 in progress · 📋 planned

| Milestone | Version | Essence | Status |
|---|---|---|---|
| M0 | 0.0.1 | Repository foundation and design | ✅ |
| M1 | 0.1.0 | The loop: `App`, modules and their graph, phases on `pragma_ecs` schedules, time and clocks, fixed step, headless runner, `RuntimeReport`, determinism, allocation-free frame | 📋 |
| M2 | 0.2.0 | Fault tolerance: attribution, circuit breaker, quarantine, recovery policies, hang monitor, crash reports, sentinel and safe mode, bounded shutdown, fault injection | 📋 |
| M3 | 0.3.0 | Transforms and states: the hierarchy, propagation, floating origin, interpolation; app states | 📋 |
| M4 | 0.4.0 | Scenes: type registry, migrations, text and binary encodings, prefabs, instantiation, snapshots, record and replay | 📋 |
| M5 | 0.5.0 | Settings, pacing and diagnostics: the settings registry and layers, frame pacing modes, budgets and degradation, `tracing`/`puffin`, `Health` | 📋 |
| M6 | 0.6.0 | Integration I: `pragma_runtime_platform` (runner, suspend/resume), `_input`, `_assets` (async loads, hot reload); a windowed example | 📋 |
| M7 | 0.7.0 | Integration II: `_renderer` (extract, pipelined frames), `_physics` (fixed step, writeback), `_audio`, `_ui` | 📋 |
| M8 | 0.8.0 | Hardening: fuzzing (module graph, scenes, settings, replays), soak tests with random faults, bench gate, semver checks | 📋 |
| M9 | 1.0.0 | Stable API, publication | 📋 |

M6 and M7 depend on the components they integrate: each integration module starts when its
component has the API it needs (platform and input M1, assets M2, renderer M3, physics M3, audio
and UI M6 in their own roadmaps). Whatever the runtime needs from a component is added there
first, by that component's process.

---

## M0 — Foundation and design ✅

- [x] Workspace, edition 2024, pinned toolchain 1.99.0, MSRV 1.88, strict lints (no panics)
- [x] Crates and layers: `pragma_runtime_core` (0); `_app`, `_transform` (1); `_scene` (2);
      `_test` (3); the `pragma_runtime` facade with the features `transform`, `scene` (4)
- [x] `deny.toml`, `layers.toml`, `tools/audit_workspace.py` (from pragma.component-ui)
- [x] CI: Windows + Linux, fmt, clippy, test, doc, each feature, MSRV, deny, audit
- [x] `RuntimeError`, depending on `pragma_core` 1.1 and `pragma_ecs` 1.0
- [x] Docs: README, architecture (the design), fault tolerance (the contract), roadmap,
      DECISIONS #1–#32, CONTRIBUTING, CHANGELOG

## M1 — The loop (0.1.0)

- [ ] `Module` trait and context traits in the core crate (DECISIONS #9); `Dependency`,
      `Criticality`
- [ ] `AppBuilder`: pool and executor from `AppConfig` (#2), the `World`, module registration
- [ ] Module graph: validation with typed errors in precedence order, stable topological order
- [ ] Phases (#11) as `pragma_ecs` schedules, built at `build`; system registration under the
      module's name; the system→module table
- [ ] Lifecycle (#10): `build`, `start` with reverse stop on an essential failure, `stop`
- [ ] `Clock`, `SystemClock`, `ManualClock`, `FrameTime`, `max_delta` (#13)
- [ ] Fixed step with the three overrun policies and `alpha` (#12)
- [ ] `FrameInput`; `HeadlessRunner` (frames, until exit, as fast as possible)
- [ ] `RuntimeReport` skeleton: times per phase and module, fixed steps, dropped time
- [ ] `examples/runtime_sim`: a small game of 3–5 modules, 100k entities, a per-frame world
      hash on 1/2/N workers against golden files (Windows and Linux)
- [ ] Tests: module graph against a naive oracle (proptest); accumulator against an exact
      rational oracle; a counting allocator over warm frames (zero allocations)
- [ ] Benchmark: the runtime's own cost per frame (target ≤ 20 µs, empty app, all phases)

**Done when:** `runtime_sim --verify 1,2,4` passes in CI; a warm frame allocates nothing; the
module graph rejects every malformed configuration with the right typed error.

## M2 — Fault tolerance (0.2.0)

- [ ] Fault attribution for systems, module callbacks and pool tasks (fault-tolerance §3.1)
- [ ] `Fault`, `FaultClass`, `RecoveryAction`, stable warning codes; `Health`
- [ ] Circuit breaker, quarantine with schedule rebuilds from a shape cache, `retry_module` (#16)
- [ ] Recovery policies and their defaults (#17)
- [ ] Heartbeat and the hang monitor (#18)
- [ ] Panic hook with the crash report, dirty-shutdown sentinel, safe mode (#20)
- [ ] Bounded shutdown (#32); bounded queues with overflow counters (#19)
- [ ] `pragma_runtime_test`: `TestApp` and every injection of fault-tolerance §5
- [ ] `runtime_sim --faults`: a deterministic fault script; hashes still equal on 1/2/N workers

**Done when:** every row of fault-tolerance §2 has a passing injection test; a child-process test
proves the crash report and the sentinel; no injected fault hangs or aborts outside the
documented fatal paths.

## M3 — Transforms and states (0.3.0)

- [ ] `Transform`, `GlobalTransform`, `Parent`, `Children`; the private `math` module (#22)
- [ ] Hierarchy commands with cycle and depth checks (#21)
- [ ] Parallel propagation skipping unchanged subtrees; iterative walk
- [ ] Floating origin and its event; `Interpolate` with `alpha`
- [ ] App states: `State<S>`, `NextState<S>`, `on_enter`/`on_exit`, `run_in` (#25)
- [ ] Tests: propagation against a sequential recursive oracle; random command sequences never
      build a cycle; benchmarks of propagation (static level, 10% moving, deep chains)

## M4 — Scenes, record and replay (0.4.0)

- [ ] `TypeRegistry` with names, versions, migrations (#23)
- [ ] Scene data model; text and binary encodings chosen by benchmark and fuzzing (#24)
- [ ] Instantiation with remapping; prefabs with overrides and nesting; opaque unknown types
- [ ] Asynchronous loading with limits; snapshots; recovery checkpoints (fault-tolerance §3.7)
- [ ] `FrameInput` recording (ring, file) and replay (#28)
- [ ] Tests: round trips; migrations; decoder limits; replay of a recorded `runtime_sim`
      session reproduces every hash

## M5 — Settings, pacing and diagnostics (0.5.0)

- [ ] Settings declaration, layers, validation, apply policies, atomic writes (#27)
- [ ] Frame pacing modes and calibration (#15)
- [ ] Budgets and degradation with hysteresis (#19)
- [ ] `tracing` spans, the `puffin` feature, `RuntimeReport` complete (#30)
- [ ] Hot reload of settings applied in `First` (#31)

## M6 — Integration I (0.6.0)

- [ ] `pragma_runtime_platform`: the platform runner on the main thread, window events into
      `FrameInput`, focus/minimize → suspend/resume
- [ ] `pragma_runtime_input`: devices and action maps into resources, recorded in `FrameInput`
- [ ] `pragma_runtime_assets`: the asset server as a module, handles as components, async
      results applied in request order, hot reload (#31)
- [ ] A windowed example on Windows and Linux

## M7 — Integration II (0.7.0)

- [ ] `pragma_runtime_renderer`: extract into `SceneCommands`, `FrameReport` into faults, device
      loss through `recover`; pipelined frames (#14) and their determinism run
- [ ] `pragma_runtime_physics`: `PhysicsCommands` from components, the physics step driven by
      the runtime's fixed step, pose writeback into `Transform`, interpolation, `PhysicsHealth`
      into faults
- [ ] `pragma_runtime_audio`: listeners and emitters from `GlobalTransform`, voices from events
- [ ] `pragma_runtime_ui`: `UiInput` from `FrameInput`, `UiOutput` to the renderer, UI reports

## M8 — Hardening (0.8.0)

- [ ] cargo-fuzz: module graph construction, scene decoders, settings files, replay files
- [ ] Nightly soak: hours of `runtime_sim` with random fault injection; memory does not grow
- [ ] Bench gate (A/B against `main`, as pragma.core #34); `cargo semver-checks`
- [ ] Integration checklist in the facade's crate docs ("Building an engine")

## M9 — 1.0.0

- [ ] API review; `#[non_exhaustive]` everywhere it belongs; sealed traits where needed
- [ ] Every public item documented with an example; publication in dependency order

## Out of scope

Windowing and the OS event loop, device input, asset formats and decoding, rendering, physics,
audio, UI algorithms, math, the editor, networking, scripting, dynamic plugin loading
(DECISIONS #1, #9). These are components the runtime integrates or growth paths
(architecture §18).
