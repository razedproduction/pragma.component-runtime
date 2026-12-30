# pragma.component-runtime roadmap

The principle, as in pragma.core, pragma_ecs and the other components: **a vertical slice before
breadth**. From M1 on, a headless example (`runtime_sim`) runs whole frames of a small game
through modules on a manual clock with a per-frame world hash, and every later milestone is
verified on it; from M2 it also runs with faults injected; windowed runs go through the
integration modules, which live in pragma.engine (DECISIONS #36).

**Editor first.** The ecosystem's first goal is a minimal working editor (pragma.engine
`docs/roadmap.md`). The runtime's part of it is the [editor slice](#editor-slice) below: M1,
the hierarchy part of M3 and the registry and scene part of M4, pulled ahead of M2.

Legend: ✅ done · 🚧 in progress · 📋 planned

**Versions.** Every completed step of the editor slice and every completed milestone is the next
minor release (DECISIONS #49): 0.1.0 = M1 (E0), 0.2.0 = E1, 0.3.0 = E3, 0.4.0 = M4 (E4). "next" in the table is the minor
version after the last release when the milestone completes.

| Milestone | Version | Essence | Status |
|---|---|---|---|
| M0 | 0.0.1 | Repository foundation and design | ✅ |
| M1 | 0.1.0 | The loop: `App`, modules and their graph, phases on `pragma_ecs` schedules, time and clocks, fixed step, headless runner, `RuntimeReport`, determinism, allocation-free frame | ✅ |
| M2 | next | Fault tolerance: attribution, circuit breaker, quarantine, recovery policies, hang monitor, crash reports, sentinel and safe mode, bounded shutdown, fault injection | 🚧 (module callbacks caught, E1) |
| M3 | next | Transforms and states: the hierarchy, propagation, floating origin, interpolation; app states | 🚧 (hierarchy and propagation, E1) |
| M4 | 0.4.0 | Scenes: type registry, migrations, text and binary encodings, prefabs, instantiation, snapshots, record and replay | ✅ (E3–E4) |
| M4b | next | Prefab links: a copy remembers its prefab, its own values are told apart, a change of the prefab reaches every copy | 📋 |
| M5 | next | Settings, pacing and diagnostics: the settings registry and layers, frame pacing modes, budgets and degradation, `tracing`/`puffin`, `Health` | 📋 |
| M6 | next | Engine support I: the runner hook, suspend/resume, async results and hot reload through `FrameInput` — what pragma.engine's platform, input and assets modules need | 🚧 (the runner hook, E1) |
| M7 | next | Engine support II: the render stage as a task, pipelined frames, fault forwarding from component reports — what pragma.engine's renderer, physics, audio and UI modules need | 📋 |
| M8 | next | Hardening: fuzzing (module graph, scenes, settings, replays), soak tests with random faults, bench gate, semver checks | 📋 |
| M9 | 1.0.0 | Stable API, publication | 📋 |

Milestones also depend on other repositories (DECISIONS #35, [integration.md](integration.md)):
M1 needs pragma_ecs E1 (event update control; in pragma_ecs 1.1.0, DECISIONS #46); M2 and M3 want E2 (per-system enable flag, with a
documented fallback) and E3/E4; the integration modules in pragma.engine need pragma.component-platform, -input and -assets
(PL1, AS1), renderer M1–M3, physics M3 plus external stepping (P1), audio M3 and UI M1–M5, and use
the components' own ECS bridges where they exist (renderer M7, UI M8, audio M8). Whatever the runtime needs is added in the other repository first.

---

## M0 — Foundation and design ✅

- [x] Workspace, edition 2024, pinned toolchain 1.99.0, MSRV 1.88, strict lints (no panics)
- [x] Crates and layers: `pragma_runtime_core` (0); `_app`, `_transform` (1); `_scene` (2);
      `_test` (3); the `pragma_runtime` facade with the features `transform`, `scene` (4)
- [x] `deny.toml`, `layers.toml`, `tools/audit_workspace.py` (from pragma.component-ui)
- [x] CI: Windows + Linux, fmt, clippy, test, doc, each feature, MSRV, deny, audit
- [x] `RuntimeError`, depending on `pragma_core` 1.1 and `pragma_ecs` 1.0 (1.1 from M1)
- [x] Docs: README, architecture (the design), fault tolerance (the contract), integration
      (contracts and upstream requirements), performance targets, roadmap, DECISIONS #1–#35,
      CONTRIBUTING, CHANGELOG, SECURITY
- [x] Consistency review against the pragma_ecs 1.0.2 and pragma_core 1.1.0 APIs: exclusive
      steps (#33), events once per frame (#34), upstream requirements (#35), corrections folded
      into #4, #8, #9, #11–#14, #16, #18, #20, #21, #23, #25, #27, #28, #32

## M1 — The loop (0.1.0)

Prerequisite: pragma_ecs E1 (integration.md §2.1) — in pragma_ecs 1.1.0 (DECISIONS #46).

- [x] `Module` trait and the concrete context types in the core crate (DECISIONS #9);
      `Dependency`, `Criticality`; panics in module callbacks caught
- [x] `AppBuilder`: pool and executor from `AppConfig` (#2), the `World`, module registration
- [x] Module graph: validation with typed errors in precedence order, stable topological order
- [x] Phases (#11) as `pragma_ecs` schedules, built at `build`; system registration under the
      module's name; the system→module table; exclusive steps (#33); the render stage
      (sequential); events updated once per frame (#34)
- [x] Lifecycle (#10): `build`, `start` with reverse stop on an essential failure, `stop`
- [x] `Clock`, `SystemClock`, `ManualClock`, `FrameTime`, `max_delta` (#13)
- [x] Fixed step with the three overrun policies (`Strict` without `max_delta`) and `alpha` (#12)
- [x] `FrameInput` with time, async results by request id and `ControlEvent`s (#28);
      `HeadlessRunner` (frames, until exit, as fast as possible)
- [x] `RuntimeReport` skeleton: times per phase and module, fixed steps, dropped time
- [x] `examples/runtime_sim`: a small game of 3–5 modules, 100k entities, a per-frame world
      hash on 1/2/N workers against golden files (Windows and Linux)
- [x] Tests: module graph against a naive oracle (proptest); accumulator against an exact
      rational oracle; every event read exactly once for 0..k fixed steps; a counting allocator
      over warm frames (zero allocations)
- [x] Benchmark: the runtime's own cost per frame (target ≤ 20 µs, empty app, all phases)

**Done when:** `runtime_sim --verify 1,2,4` passes in CI; a warm frame allocates nothing; the
module graph rejects every malformed configuration with the right typed error.

What was built and decided on the way: DECISIONS #37–#46. An optional module whose `start`
fails is left out but its systems keep running until M2's quarantine (#40); faults inside a frame
are recorded in the report, not returned (#41). Measured: 2.4 µs per frame with every phase, 0.3
µs per extra fixed step (`docs/performance.md` §4).

## M2 — Fault tolerance (0.2.0)

Wants pragma_ecs E2, E3 and pragma.core C1; each has a fallback (integration.md §2).

- [ ] Fault attribution for systems, exclusive steps, render tasks, module callbacks and pool
      tasks (fault-tolerance §3.1)
- [ ] `Fault`, `FaultClass`, `RecoveryAction`, stable warning codes; `Health`
- [ ] Circuit breaker, quarantine through the enable flag (or the stand-in fallback),
      `retry_module` (#16)
- [ ] Recovery policies and their defaults (#17)
- [ ] Heartbeat and the hang monitor on the wall clock (#18)
- [ ] Process-wide panic hook with the crash report, `data_dir`, dirty-shutdown sentinel, safe
      mode (#20)
- [ ] Shutdown with `stop_timeout` / `stop_timeout_fatal` (#32); bounded queues with overflow
      counters (#19); supervisor decisions recorded as `ControlEvent`s (#28)
- [ ] `pragma_runtime_test`: `TestApp` (the frame-driving part since E1) and every injection of
      fault-tolerance §5
- [ ] `runtime_sim --faults`: a deterministic fault script; hashes still equal on 1/2/N workers

**Done when:** every row of fault-tolerance §2 has a passing injection test; a child-process test
proves the crash report and the sentinel; no injected fault hangs or aborts outside the
documented fatal paths.

## M3 — Transforms and states (0.3.0)

- [x] `Transform`, `GlobalTransform`, `Parent`, `Children`; `pragma_math` 0.3 from git instead of
      the private `math` module (#22, #47) — E1
- [x] Hierarchy commands with cycle and depth checks; `Parent`/`Children` without public
      constructors (#21, #47) — E1
- [x] Propagation as an exclusive step from the changed set (a kept `Query` with `Changed<T>`);
      orphans of plain despawns detached (the per-frame parent check until pragma_ecs E4);
      parallel subtrees; iterative walk (#47) — E1
- [ ] **Large worlds** (#55): the place of an object in the world in `f64`, instead of a floating origin. Measured before it is
      built: propagation, memory and extraction with 100 000 and a million objects, 0 %, 10 % and 100 % moving, against
      today's `f32`. To be answered with it: what a root gives as its place (`Transform` is `f32`, and of a root it is
      the place in the world), the scene format and its migration, the inspector, and what physics gets. Tests: a movement of 1 cm
      looks the same at the origin and 1000 km away; two players 5000 km apart in one world are both exact
- [ ] `Interpolate` with `alpha`
- [ ] App states: `State<S>`, `NextState<S>`, `on_enter`/`on_exit`, `run_in` through the enable
      flag (#25)
- [x] Tests: propagation against a sequential recursive oracle; random command sequences never
      build a cycle; benchmarks of propagation (static level, 10% moving, deep chains) — E1

## M4 — Scenes, record and replay (0.4.0)

### E4 import step 0a review (2026-12-16)

[Implementation diff](https://github.com/razedproduction/pragma.component-runtime/compare/077aec1...37783a7)
on `codex/runtime-scene-ids`. Scene spawn, despawn and lookup now share a world index.
Fresh allocates ids for copies. Preserve checks conflicts before undo. Add assigns ids
on collision. Snapshot restore and both file encodings retain the allocation cursor.
See #53 for compatibility and the raw ECS synchronization contract.

Windows checks passed on Rust 1.99 with fmt, strict workspace and each-feature Clippy,
workspace tests including doctests and replay, rustdoc, audit (warnings), deny and
release runtime_sim verification over 300 frames with 1, 2 and 4 workers. Rust 1.88
all-target workspace tests passed with a separate final scene rerun. Workspace doctests
passed on retry after a concurrent rebuild invalidated compiled dependencies.

Linux and hosted CI remain unverified. Editor command migration and engine integration
follow separately. Review question — should cursor-bearing files use a new version
marker to improve diagnostics in older readers?


- [x] `TypeRegistry` with stable names and versions; reflection with field enumeration, typed
      and dynamic field access, inspector metadata and a derive macro (#50) — E3
- [x] Migrations between type versions (#23, #52) — E4
- [x] Scene data model and the text encoding, with round-trip proptests (#24, #51) and the binary encoding, chosen by benchmark with decoder limits and proptest fuzzing (#24, #52) — E4
- [x] Instantiation with remapping, atomic, hierarchy through commands (#51) — E4
- [x] Instantiation as an exclusive step; prefabs with overrides and nesting; opaque unknown types (#52) — E4
- [x] Snapshots of the registered state, restored on stop (#51) — E4
- [x] Asynchronous loading with limits; recovery checkpoints (fault-tolerance §3.7) (#52) — E4; the supervisor's use of the recovery file is M2
- [x] `FrameInput` recording (ring, file) and replay (#28, #52) — E4
- [x] Tests: round trips; migrations; decoder limits; replay of a recorded `runtime_sim`
      session reproduces every hash — E4

## M4b — Prefab links

Requested by the owner on 2026-12-25 (DECISIONS #54). M4 flattens a prefab when a scene is loaded and
forgets where the copy came from, so a saved scene no longer follows its prefab. This milestone
keeps the link. The editor's prefab milestone (pragma.component-editor M3) needs it.

- [ ] The world keeps, for each copy, its prefab and the prefab entity behind each of its entities;
      nested prefabs keep the whole chain
- [ ] Saving writes the link and the copy's own values instead of the expansion, in both encodings;
      an unchanged copy stays a few lines of text
- [ ] The scene ids of a copy's entities are the same after save and load, so references, selection
      and history that point into a copy stay valid
- [ ] Queries for tools: is this value the copy's own or the prefab's, and from which level; how many
      copies does a prefab have
- [ ] Operations: reset a value to the prefab's, apply a value or a whole copy to the prefab, unlink a copy
- [ ] A changed prefab updates its copies at one point of the frame, in a fixed order, and keeps their own
      values; if the update fails, the world is untouched
- [ ] A missing or broken prefab gives a warning; the link and the copy's own values survive a save
- [ ] Snapshots, checkpoints and replays keep the links; scenes of the older format load as before
- [ ] Limits on nesting and expanded entities stay; fuzzing covers the new records
- [ ] Benchmark: load, save and update of a scene with many copies, against the flattened scene

**Done when:** a scene with 1000 copies of a prefab is saved and loaded with its links; one change of the
prefab reaches all of them except the values that a copy has changed itself, with identical world
hashes on 1, 2 and 4 workers.

**Open, to be settled at the start of the milestone:** entities and components added to or removed from
a copy (recorded as differences or refused; never lost silently), and the exact form of the
format change.

## M5 — Settings, pacing and diagnostics (0.5.0)

- [ ] Settings declaration, layers, validation, apply policies, atomic writes (#27)
- [ ] Frame pacing modes and calibration (#15)
- [ ] Budgets and degradation with hysteresis (#19)
- [ ] `tracing` spans, the `puffin` feature, `RuntimeReport` complete (#30)
- [ ] Hot reload of settings applied in `First` (#31)

## M6 — Engine support I (0.6.0)

The integration modules themselves are pragma.engine's (DECISIONS #36); this milestone is what
they need from the runtime.

- [x] The runner hook: an external runner on the main thread builds `FrameInput` (with its own
      events, `FrameInput::events`) and calls `app.frame`; suspend/resume; `data_dir` given by
      the runner; single steps while paused (#48) — E1
- [ ] Async results by request id through `FrameInput`; hot reload notifications applied in
      `First` (#31)
- [ ] `runtime_sim` driven through a test runner that behaves like the platform runner

## M7 — Engine support II (0.7.0)

- [ ] The render stage as a task with the renderer's lifetime rules; pipelined frames (#14) and
      their determinism run
- [ ] Fault forwarding API for component reports (`FrameReport`, `PhysicsHealth`, UI reports)
      into `Fault`s attributed to the forwarding module
- [ ] Interpolation `alpha` and the places of large worlds (#55) as the physics and renderer modules
      consume them

## Editor slice

Pulled ahead for stage E0–E4 of pragma.engine's roadmap; each item keeps the final public API.

- [x] E0: M1 complete (0.1.0)
- [x] E1 (0.2.0): from M3, `Transform`, `GlobalTransform`, `Parent`, `Children`, hierarchy
      commands, propagation (floating origin and interpolation later); panics in module
      callbacks caught (the rest of M2 later); the runner hook of M6; a first `TestApp`
      (DECISIONS #47–#49)
- [x] E3 (0.3.0): **the reflection ADR** (pragma.engine DECISIONS #7, here #50):
      `pragma_runtime_reflect` — `Reflect` and its derive, `Value`, field paths with typed and
      dynamic access, inspector metadata (ranges, step, hidden, read-only, units, color),
      `TypeRegistry` with stable names and component access on entities by name; one mechanism
      for scenes, the editor's inspector, undo and the UI property grid; `Transform`,
      `GlobalTransform`, `Parent`, `Children`, `Name` and the math types registered
- [ ] E4: from M4, scenes in the text encoding with save and load, snapshots; `FrameInput`
      recording and replay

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
