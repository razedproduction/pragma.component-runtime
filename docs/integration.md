# Integration with the ecosystem

Status: **design** (M0). This document is the runtime's contract with the components it builds
on and integrates: what each integration module does, what it relies on, and what the runtime
needs added upstream. Decisions: [DECISIONS.md](../DECISIONS.md) #7, #33–#36.

The integration modules themselves live in **pragma.engine** (DECISIONS #36), named
`pragma_engine_<component>`; the names `pragma_runtime_<component>` below refer to them. This
document stays here as the contract they follow and the list of upstream requirements.

**Rule** (DECISIONS #35): something the runtime needs from a component is added in that
component's repository first, by its process (a decision record there, its tests, its release);
the runtime never works around a component's API. Each requirement below names the runtime
milestone it blocks and the fallback if it cannot land in time.

## 1. Integration modules

Components are ECS-agnostic; several plan a `pragma_ecs` bridge in their own repository. An
integration module (`pragma_runtime_<component>`, layer 5) **uses that bridge where it exists**
and adds what only the engine knows: the phase each part runs in, driving the component's frame,
the fixed step, the render stage, and turning the component's reports into faults (architecture
§4).

| Module | Component (its milestone the module needs) | Phases | Faults it forwards |
|---|---|---|---|
| `pragma_runtime_platform` | pragma.component-platform M1 (window, event loop, DPI, surfaces) | the runner; `data_dir`; suspend/resume | window or surface loss, event loop errors |
| `pragma_runtime_input` | pragma.component-input M1 (keyboard, mouse), M3 (action maps) | `FrameInput` → `PreUpdate` action maps | device lost, invalid bindings |
| `pragma_runtime_assets` | pragma.component-assets M1 (VFS, async loads, handles, hot reload) | requests from systems; results through `FrameInput`; reloads in `First` | failed loads per asset, failed reloads |
| `pragma_runtime_renderer` | pragma.component-renderer M1–M3 (frame loop, assets, 3D scene); its `pragma_renderer_ecs` bridge M7 | `Extract` (bridge systems), render stage (`Renderer::render`), `Last` (report) | `FrameReport` degradations, quarantined features, device loss → `recover` |
| `pragma_runtime_physics` | pragma.component-physics M3 (frame graph, `PhysicsFrame`, fixed step); no ECS bridge planned, so the translation lives here | `FixedUpdate` (commands, one step, events), `PostUpdate` (pose writeback) | `PhysicsHealth` entries, `desync_risk` |
| `pragma_runtime_audio` | pragma.component-audio M3 (`AudioEngine`, `AudioCommands`); its `pragma_audio_ecs` bridge M8 | `Extract` (listener and emitter poses, voices from events), render stage (audio update) | device loss and recovery (audio M7), budget reports |
| `pragma_runtime_ui` | pragma.component-ui M1–M5 (frame, input, output); `pragma_ui_renderer` M6, `pragma_ui_ecs` M8 | `PreUpdate` (`UiInput` from `FrameInput`), `Update` (UI frame), `Extract` (`UiOutput` to the renderer) | `UiReport` warnings, handler panics contained by the UI |

Until a component's ECS bridge ships, its integration module contains a minimal translation of
its own, replaced by the bridge when it lands (a minor release of the runtime).

## 2. Upstream requirements

### 2.1 pragma_ecs (pragma.component-ecs)

| # | Requirement | Why | Blocks | Fallback |
|---|---|---|---|---|
| E1 | A schedule option that turns off the automatic event update at the sync point, and a public way to update every event type of a world once (`World::update_events`) | Events must live a fixed number of *frames*, not of sync points (architecture §5, DECISIONS #34) | M1 | none acceptable: events written in fixed steps would be lost; M1 waits for E1 |
| E2 | A per-system enable flag on a built `Schedule` (`set_enabled(name, bool)`): a disabled system stays in the graph, runs as a no-op, keeps its state | Quarantine and app states without rebuilding schedules (architecture §9, §11.1) | M2, M3 | rebuild with inert stand-ins (same name and edges, no access); resets the phase's system state; reported as a degradation |
| E3 | `Schedule::run` reports every failed system of a run, not only the first | Attribution of every fault (fault-tolerance §3.1) | M2 | the first failure is attributed, the others are counted |
| E4 | Despawn detection: the entities despawned since a tick the caller keeps (as `Query` keeps its own tick for `Changed<T>`) | An entity despawned with plain `despawn` leaves its children with a dangling `Parent`; the hierarchy step must detach them (architecture §8). `Changed<T>` itself already works across runs: a `Query` keeps its own `last_run` (pragma_ecs #27) | M3 | the hierarchy step checks `World::contains` for the parent of every entity with a `Parent` each frame: O(children), measured in the M3 benchmarks |

All four are additive (minor releases of pragma_ecs 1.x). Tracked in §4.

### 2.2 pragma.core

| # | Requirement | Why | Blocks | Fallback |
|---|---|---|---|---|
| C1 | Per-pool-thread "current task" cells (today the debug-only watchdog's cells, pragma.core #29) available in release behind a `PoolConfig` setting, readable from another thread without allocation | The hang monitor names the systems in flight in a shipped game (architecture §11.4) | M2 (not blocking) | release reports name the phase only |

### 2.3 Components

| # | Component | Requirement | Why | Blocks |
|---|---|---|---|---|
| P1 | physics (`pragma_physics_graph`) | External stepping: the host runs exactly one step per call with a given `dt` and step index, with the accumulator of physics §3.3 off | One accumulator per app (DECISIONS #12) | M7 |
| P2 | physics | `shift_origin` (already planned, physics #18, M5) as a command applied at a step boundary, deterministic, shifting all world-space state | Floating origin (architecture §8) | M7 (large worlds only) |
| R1 | renderer | Already planned: `SceneCommands`, `Send` renderer, `FrameReport`, `recover` (renderer §3, §12). The floating origin maps to the renderer's `f64` origin (renderer §6.1), so no shift command is needed | — | — |
| A1 | audio | Already planned: `AudioCommands`, listener pose, device recovery | — | — |
| U1 | UI | Already planned: `UiInput` as data, `UiOutput`, reports (UI §3) | — | — |
| PL1 | platform | A runner-friendly event loop API (the host calls a pump function on the main thread, or the platform calls back once per frame), focus and minimize events, the per-user data directory | The platform runner (architecture §14) | M6 |
| AS1 | assets | Load requests with ids, completion polled without blocking, hot-reload notifications as data | Async results through `FrameInput` (architecture §13) | M6 |

## 3. Versions

The runtime depends on `pragma_core` 1.x and `pragma_ecs` 1.x from crates.io and re-exports
both (until pragma_ecs 1.1.0 is on crates.io, `pragma_ecs` comes from its release commit,
DECISIONS #37, #45); a major version of either is a major version of the runtime. Integration modules depend
on their component's facade with a caret requirement and on the runtime crates with an exact
one. They are **outside the lockstep** of DECISIONS #4: each has its own version, so a
component's major release is a major release of that integration module only, not of the
runtime, which is why each lives in its own crate.

## 4. Tracking

| Requirement | Issue | Status |
|---|---|---|
| E1 | [pragma.component-ecs#14](https://github.com/razedproduction/pragma.component-ecs/issues/14) | done in pragma_ecs 1.1.0 (released into `main`, `f182ca3`; not yet on crates.io); the runtime builds against that commit until it is published (DECISIONS #37, #45). The API matches #34 as designed |
| E2 | [pragma.component-ecs#15](https://github.com/razedproduction/pragma.component-ecs/issues/15) | open |
| E3 | [pragma.component-ecs#16](https://github.com/razedproduction/pragma.component-ecs/issues/16) | open |
| E4 | [pragma.component-ecs#17](https://github.com/razedproduction/pragma.component-ecs/issues/17) | open |
| C1 | [pragma.core#26](https://github.com/razedproduction/pragma.core/issues/26) | open |
| P1 | [pragma.component-physics#3](https://github.com/razedproduction/pragma.component-physics/issues/3) | open |
| P2 | [pragma.component-physics#4](https://github.com/razedproduction/pragma.component-physics/issues/4) | open; physics already plans `shift_origin` (physics #18, M5) |
| PL1 | [pragma.component-platform#1](https://github.com/razedproduction/pragma.component-platform/issues/1) | open |
| AS1 | [pragma.component-assets#1](https://github.com/razedproduction/pragma.component-assets/issues/1) | open |
