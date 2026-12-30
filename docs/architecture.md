# Architecture

Status: **M1 and E1 implemented.** §3 (modules, the graph, the lifecycle without quarantine,
suspend/resume), §5 (the frame, sequential render stage, events once per frame), §6 (time), §7
(fixed step; the `Interpolate` flag is M3), §8 without the floating origin, the `FrameInput` part
of §13, the headless runner and the runner hook of §14 and the `RuntimeReport` skeleton of §15
are built, with what M1 and E1 decided in DECISIONS #37–#49; the rest is design. Each section names the milestone that implements it
(`docs/roadmap.md`). The
reasons are in `DECISIONS.md`, the fault model in [fault-tolerance.md](fault-tolerance.md), what
the runtime needs from other components in [integration.md](integration.md). API sketches are
illustrative: names and signatures are settled in the milestone that implements them and
recorded there.

The goals, in order of priority when they conflict:

1. **Fault tolerance.** A failing system, a module that cannot start, a lost device, a corrupt
   scene or settings file, a hung task or a panic degrades the game or stops it in order, with a
   report; it never corrupts state silently, never hangs without a diagnosis and never loses the
   reason. The runtime is the place where the faults of every component are finally handled.
2. **Speed.** The runtime's own cost per frame is a few microseconds and allocates nothing in a
   steady state; everything parallel runs on the one pragma.core pool; simulation of frame N+1
   can overlap rendering of frame N.
3. **Composability.** An engine is a set of modules over one `World`. The built-in integrations
   (platform, input, assets, renderer, physics, audio, UI) are modules with exactly the access a
   third-party module has.
4. **The ecosystem's rules.** Pure Rust, no `unsafe`, no panics, typed errors, layered crates,
   determinism, every property checked in CI (as pragma.core, pragma_ecs and the other
   components).

## 1. Place in the stack

```
game                        gameplay modules and systems, content
pragma.engine               integration modules: platform, input, assets,          (DECISIONS #36)
                            renderer, physics, audio, ui
pragma_runtime              facade: features `transform`, `scene`                  <- this repository
  ├─ pragma_runtime_scene   scenes, prefabs, snapshots
  ├─ pragma_runtime_transform  transform hierarchy and propagation
  ├─ pragma_runtime_app     App, module graph, frame loop, fixed step, states, supervisor
  ├─ pragma_runtime_reflect reflection: Reflect + derive, Value, paths, TypeRegistry
  └─ pragma_runtime_core    Module contract, errors, time, frame input, reports, settings model
<component>_ecs bridges     ECS components → component commands (renderer M7, UI M8, audio M8)
pragma_ecs (1.x)            World, components, queries, systems, schedules, commands, events
pragma_core (1.x)           thread pool, frame graph, async tasks
```

Every pragma component draws the same line: the window, the game loop, transforms, asset files,
"App/plugins" are *the engine's* decisions (pragma.core #1, pragma_ecs #1, renderer #1, UI #1;
physics #1 names this repository for the transform hierarchy). **This component is that engine
layer.** It owns no rendering, physics or audio algorithms; it owns the order in which they run,
the data they exchange and what happens when one of them fails.

The runtime is the one place that **creates** the pragma.core `ThreadPool` and `Executor`
(DECISIONS #2). Components receive them; nothing else in the process starts a pool. The only
thread the runtime starts besides the pool is the hang monitor (§11.4, DECISIONS #18).

## 2. Crates and layers

| Layer | Crate | Contents |
|---|---|---|
| 0 | `pragma_runtime_core` | the `Module` trait and the context types `BuildCx`, `StartCx`, `StopCx`; `Phase`; `RuntimeError`; `Clock`, `SystemClock`, `ManualClock`, `FrameTime`, `FixedTime`; `FrameInput`, `ControlEvent`; `RuntimeReport`, `Fault`, `Health`, `Degradation`, warning codes; the settings model; re-exports `pragma_core`, `pragma_ecs` |
| 0 | `pragma_runtime_reflect_derive` | `#[derive(Reflect)]` (proc-macro; DECISIONS #50) |
| 1 | `pragma_runtime_reflect` | `Reflect`, `TypeInfo` and `FieldMeta`, `Value`, field paths (`ReflectPath`), `TypeRegistry` with component access by name (§10, DECISIONS #50) |
| 1 | `pragma_runtime_app` | `App`, `AppBuilder`, the module graph, phase schedules, exclusive steps, the frame loop, fixed step, frame pacing, the render stage and pipelined frames, app states, runners, the supervisor, the hang monitor, crash reports |
| 2 | `pragma_runtime_transform` | `Transform`, `GlobalTransform`, `Parent`, `Children`, hierarchy commands, the propagation step, floating origin, `TransformModule` |
| 3 | `pragma_runtime_scene` | `Scene` data, text and binary encodings, migrations, prefabs, instantiation with entity remapping, snapshots, `SceneModule` |
| 4 | `pragma_runtime_test` | `TestApp`: headless deterministic frames, scripted input, world hashes, worker-count comparison, fault injection |
| 5 | `pragma_runtime` | facade: re-exports, features; a prelude from M1 |
| — | (pragma.engine) | the integration modules, one per component, live in the engine repository (DECISIONS #36) |

**The module rule** (DECISIONS #9). The `Module` trait and its context types live in
`pragma_runtime_core`. The contexts are concrete structs, not trait objects: registering a
system is generic over `pragma_ecs::IntoSystem<M>`, and a generic method cannot be called
through `dyn`. A context holds the phases' `pragma_ecs::ScheduleBuilder`s and the runtime's
registries, which the app fills and consumes. So the layer-1 crates stay siblings —
`TransformModule` ships in the transform crate without depending on the app — and a third-party
module depends on `pragma_runtime_core` alone, with exactly the access the built-in modules have.

All crates share one version (lockstep, internal dependencies `=X.Y.Z`); users depend on the
facade, integration modules on the crates they need.

## 3. The application and modules (M1, DECISIONS #9, #10)

```rust
// Sketch (M1).
let mut app = App::builder(AppConfig::default())?      // creates the pool, executor, World
    .module(TransformModule::default())?
    .module(PhysicsModule::new(PhysicsConfig::default()))?   // pragma_engine_physics (pragma.engine)
    .module(RenderModule::new(render_config))?               // pragma_engine_renderer (pragma.engine)
    .module(GameModule)?                                      // the game's own
    .build()?;                       // validates the module graph and every phase schedule
app.run(HeadlessRunner::frames(600))?;   // or the platform runner (M6)
```

```rust
pub trait Module: Send + 'static {
    /// Stable, unique name: `"pragma.physics"`, `"game.combat"`. Names systems, faults, settings.
    fn name(&self) -> &'static str;
    /// Required and optional dependencies by name; resolved and checked at `build`.
    fn dependencies(&self) -> &[Dependency] { &[] }
    /// Essential (its failure stops the app) or Optional (its failure quarantines it).
    fn criticality(&self) -> Criticality { Criticality::Essential }
    /// Registration: systems into phases, exclusive steps, render tasks, resources, events,
    /// settings, scene types. No I/O.
    fn build(&mut self, cx: &mut BuildCx<'_>) -> Result<(), RuntimeError>;
    /// Acquisition: devices, files, network. May fail; may be retried by the supervisor.
    fn start(&mut self, cx: &mut StartCx<'_>) -> Result<(), RuntimeError> { Ok(()) }
    /// Recovery after a fault of this module. The default is `stop` then `start`.
    fn recover(&mut self, cx: &mut StartCx<'_>, fault: &Fault) -> Result<(), RuntimeError> {
        self.stop(&mut cx.as_stop())?;
        self.start(cx)
    }
    /// Release, in reverse dependency order; watched by the stop timeout.
    fn stop(&mut self, cx: &mut StopCx<'_>) -> Result<(), RuntimeError> { Ok(()) }
}
```

- **Static modules only.** Modules are Rust values linked into the game. No dynamic libraries:
  a Rust ABI is not stable and loading one needs `unsafe` (DECISIONS #9). Mods and scripting are
  growth paths over data and a sandbox, not over native plugins (§18).
- **The module graph** is validated once in `build`, like the frame graph: `DuplicateModule` →
  `MissingDependency` (a required one) → `DependencyCycle`, each naming the modules. The order
  is a stable topological sort with registration order as the tie-break, so the same set of
  modules always builds, starts and stops in the same order.
- **Ownership of systems.** A module registers systems under its own name
  (`"pragma.physics/step"`); the runtime keeps a table from every system to its module, built at
  `build`, so a failure anywhere in a frame is attributed to a module without parsing strings at
  run time. Ordering across modules uses these full names.
- **Optional dependencies.** `Dependency::optional("pragma.audio")` orders the module after
  audio if audio is present and keeps it alive if audio is quarantined; a required dependency
  that is quarantined quarantines its dependents (the closure is computed once per graph).
- **Panics in module callbacks** (`build`, `start`, `recover`, `stop`) are caught by the app
  (`catch_unwind`) and become faults of that module, like a panic in a system.

### 3.1 Lifecycle

```
Created ─build─► Built ─start─► Running ◄──resume── Suspended
                   │              │      ──suspend─►
                   │              ├── quarantine / recover (supervisor, §11) ──┐
                   │              ▼                                            │
                   └─────────► Stopping ─► Stopped                 Degraded / SafeMode
```

- `build` runs every module's `build` in graph order, then builds every phase schedule
  (`pragma_ecs` rejects conflicting systems without an order with `AmbiguousOrder`, which maps to
  `RuntimeError::Schedule { phase, .. }`). Nothing is acquired yet, so a failing `build` leaves
  nothing to release.
- `start` runs every module's `start` in graph order. A failure of an essential module stops the
  ones already started in reverse order and returns the error; a failure of an optional one
  quarantines it (and its required dependents) and the app runs without it, with a `Fault` in
  the first report.
- `Suspended` (the window minimized, the app in the background; `ControlEvent::Suspend` /
  `Resume` from the runner): the render stage (and with it audio output) stops, the simulation
  either pauses (`SuspendPolicy::Pause`, default) or keeps running (`Run`); phases still run so
  the runner's events are handled; pacing in the background (no busy loop) is M5 (DECISIONS
  #48).
- Shutdown (§11.6) always runs `stop` in reverse order.

## 4. The world and data flow (DECISIONS #7, #8, #29)

- **One `pragma_ecs::World`** holds the engine's state: entities with components, and resources
  (time, settings, input state, reports, component handles). The app owns it and lends it to
  each phase's schedule.
- **Components are ECS-agnostic** by their own decisions; several plan a `pragma_ecs` bridge in
  their own repository (renderer M7, UI M8, audio M8). An integration module here **uses the
  component's bridge where one exists** and does not duplicate it; it adds what a bridge cannot
  know: the phase each part runs in, driving the component's frame, the fixed step, and turning
  the component's reports into faults. Where no bridge exists (physics, platform, input,
  assets), the integration module contains the translation itself. The pattern is the same
  either way:
  1. gameplay systems write ECS components and events;
  2. *extract/command* systems translate changes (`Changed<T>`, `Added<T>`, removals) into the
     component's command queue (`SceneCommands`, `PhysicsCommands`, `UiCommands`, …) —
     O(changes), never O(world);
  3. the component runs (as pool tasks);
  4. *writeback* systems read the component's output (`PhysicsFrame`, `UiOutput`, reports) and
     write ECS components (poses → `Transform`) and events (contacts → events).
- **No callbacks across modules.** Events are `pragma_ecs` events, commands are queues. A
  callback bus would make order depend on registration and threads and hide which module failed.

## 5. The frame (M1, DECISIONS #11, #33, #34)

A frame is a fixed sequence of **phases**. Each phase is one `pragma_ecs::Schedule` built once;
inside a phase, systems run in parallel on the pool wherever their access allows, ordered by
`before`/`after` where they conflict. Between phases there is a sync point (the schedule's
deferred commands applied), after which the phase's **exclusive steps** run.

```
 main thread (runner)                     pool (through the phase schedules)
 ────────────────────                     ───────────────────────────────────────────────────
 0. pump      platform events, input, ready async results → FrameInput   (runner, main thread)
 1. First     apply FrameInput: time, state transitions, async results, reloads, settings
 2. PreUpdate input mapping → actions, commands from the network and tools
 3. Fixed     0..k × FixedUpdate (accumulator, §7): physics, deterministic gameplay
 4. Update    variable-rate gameplay, AI, animation
 5. PostUpdate  writebacks, then the propagation step (§8)
 6. Extract   build component command buffers from the world (renderer, audio, UI)
 7. render stage  render tasks consume the buffers — never the world (§5.1)
 8. Last      event update, RuntimeReport, supervisor decisions, pacing (§5.2)
```

- **Fixed list, ordered contents.** Modules add systems to phases; they cannot add phases
  (DECISIONS #11). A fixed list keeps every engine built on the runtime understandable by
  reading one table, and lets integration modules rely on what has happened before them
  (transforms are propagated before Extract, in every game). Ordering inside a phase uses
  `pragma_ecs` ordering by system name.
- **Exclusive steps** (DECISIONS #33). Some work needs the whole world: random access by
  `Entity` (hierarchy propagation, instantiating a scene), applying a snapshot, structural
  changes in bulk. `pragma_ecs` systems never get `&mut World` and views have no access by
  `Entity`, so such work is an exclusive step: `fn(&mut World, &ThreadPool) -> Result<(), E>`,
  registered by a module at the end of a phase, run on the main thread after the phase's sync
  point, in registration order, with parallel inner loops on the pool (`Query::par_for_each`).
  Exclusive steps are attributed, timed and fault-contained like systems; they are few and
  coarse by design.
- **The render stage is not a schedule.** It is a list of render tasks registered by modules
  (`RenderTask::run(&mut self, &ThreadPool, &mut RenderInput) -> Result<RenderOutcome, E>`) that
  own their component (the `Renderer`, the audio engine, the UI output) and consume the buffers
  Extract produced. Not touching the world is what lets the stage overlap the next frame.
- **Events once per frame** (DECISIONS #34). `pragma_ecs` updates an event type at the sync point
  of every schedule that uses it, so an event's two-update lifetime would depend on how many
  phases and fixed steps use the type: events written in the first of four fixed steps would be
  dropped before `Update` reads them. The runtime therefore builds its schedules with event
  updates turned off and updates every event type exactly once per frame in `Last`: every reader
  in every phase sees every event once, within the frame it was written or the next. This needs
  a schedule option in pragma_ecs (integration.md §2.1); it is a prerequisite of M1.
- **`FrameInput` is the only way in.** Everything external — the frame's real time, platform
  events, input, completed async loads, network packets, supervisor decisions (§13) — enters the
  frame as data in `FrameInput` at step 0, so a frame is a function of `(World, FrameInput)`.
- **Allocation-free.** Schedules, the system→module table, report buffers, render input buffers
  and the fixed-step state are built at `build`/`start` and reused; a steady-state frame
  allocates nothing in runtime code (checked with a counting allocator, as pragma.core's
  `tests/alloc.rs`).
- **The runtime's own cost** is the schedule runs plus bookkeeping; the target is ≤ 20 µs per
  frame for an empty app with all phases on 8 cores ([performance.md](performance.md)).

### 5.1 Pipelined frames (M7, DECISIONS #14)

```
frame N     First … PostUpdate  Extract ┐
                                        └► render stage N  (one side of pool.join)
frame N+1                 First … PostUpdate  Extract ┐   ← the other side
                                                      └► render stage N+1
```

- `FrameMode::Sequential` (default until M7 ships, simplest to debug): the render stage runs
  after Extract in the same frame.
- `FrameMode::Pipelined`: Extract fills one of two sets of `Send` buffers. The runner pumps
  frame N+1's `FrameInput` on the main thread first; then `First`…`Extract` of N+1 runs as the
  first side of `pool.join` (on the calling, main thread) and the render stage of frame N as the
  second side (on a worker; render tasks own `Send` components, renderer §3), each with its own
  set of buffers. The render stage never reads the world, so there is nothing to lock and
  the overlap cannot change the simulation (the determinism suite runs both modes). One frame of
  latency is the documented cost; latency-sensitive games stay sequential.
- The outcome of a render task (presented, skipped, failed) is returned to the main thread when
  the `join` completes and handled by the supervisor in the `Last` of the frame that joined it.

### 5.2 Frame pacing (M5, DECISIONS #15)

| Mode | Behavior |
|---|---|
| `Present` (default with a renderer) | the renderer's `begin_frame` paces to the display (vsync and frames in flight, from pragma_rhi); the runtime does not sleep |
| `Target(hz)` | the runtime waits until the next deadline: OS sleep for the coarse part, `yield` for the last ≤ 1 ms (slack calibrated from measured oversleep); no FFI timers |
| `Unlimited` | no waiting (benchmarks, servers that pace themselves) |
| `Background(hz)` | applied automatically while unfocused or suspended (default 10 Hz) |

Waiting never holds the pool: workers park; background async work continues.

## 6. Time (M1, DECISIONS #13)

```rust
pub trait Clock: Send { fn now(&mut self) -> Duration; }   // monotonic, since start
// SystemClock (Instant), ManualClock (tests, replays, servers stepping by hand).

pub struct FrameTime {                    // a world resource, written only in First
    pub frame: Tick,                      // pragma_core Tick: frame index
    pub real_delta: Duration,             // measured, unclamped (for diagnostics only)
    pub delta: Duration,                  // virtual: clamped to max_delta, scaled, 0 when paused
    pub elapsed: Duration,                // virtual time since start
    pub scale: f64, pub paused: bool,
}
pub struct FixedTime { pub step: Tick, pub dt: Duration, pub alpha: f32, pub backlog: Duration }
```

- **Systems never read a clock.** Time comes from `FrameTime`/`FixedTime`; the clock is read once
  per frame by the runner into `FrameInput`. This is what makes replays exact and lets a test run
  a minute of game in milliseconds. (The hang monitor is the one exception: it always uses the
  wall clock, §11.4.)
- **`max_delta` (default 250 ms)** clamps a long frame (a breakpoint, a loading hitch, a laptop
  waking up) so the game does not jump; the clamped time is counted in the report. It does not
  apply in `Strict` fixed-step worlds (§7), where no time may be lost.
- The effective time scale is the game's `scale` times the `SlowDown` factor of §7.
- Durations are integer nanoseconds (`Duration`), never accumulated `f32` seconds; `f32`
  seconds are derived per frame for convenience.

## 7. Fixed step (M1, DECISIONS #12)

```
acc += delta              // in Strict: the unclamped real delta
k = 0
while acc >= dt and k < max_steps_per_frame:  run FixedUpdate; acc -= dt; step += 1; k += 1
if acc >= dt: overrun policy
alpha = acc / dt          // FixedTime::alpha, for interpolation in Extract
```

| Overrun policy | Behavior | For |
|---|---|---|
| `DropTime` (default) | the remainder above one `dt` is dropped and counted | single-player games: no spiral of death |
| `SlowDown` | the remainder is kept, and the virtual clock is slowed (factor < 1) until it is consumed | simulations where dropping time is visible |
| `Strict` | nothing is dropped and `max_delta` does not apply; the backlog is carried to the next frames and reported (`FixedTime::backlog`) | networked lockstep and rollback (physics #46, #47): catching up or slowing down is the network layer's decision |

- `dt` defaults to 1/60 s and is a setting. **One accumulator per app**: physics plans its own
  accumulator in `physics.step` (physics §3.3); under the runtime, the physics integration module
  drives exactly one physics step per `FixedUpdate`, which needs an "external stepping" mode in
  `pragma_physics_graph` (integration.md §2.3).
- Each `FixedUpdate` run is a full schedule run with its sync point; a fault in one step is
  counted once per step and does not cancel the remaining steps of the frame.
- **Interpolation.** Entities flagged `Interpolate` keep their previous and current
  `GlobalTransform`; Extract blends them with `alpha`, so rendering is smooth at any display rate.

## 8. Transforms (M3, DECISIONS #21, #22)

```rust
pub struct Transform { pub translation: Vec3, pub rotation: Quat, pub scale: Vec3 }  // local
pub struct GlobalTransform(Affine3);                                                 // derived
pub struct Parent(Entity);      // no public constructor
pub struct Children(Vec<Entity>); // no public constructor; kept in the order of `set_parent`
```

- **The hierarchy changes only through hierarchy commands** (`set_parent`, `remove_parent`,
  `despawn_recursive`), applied by an exclusive step at the end of each phase. `Parent` and
  `Children` have no public constructor, so no other code can insert them with plain component
  commands. `set_parent` rejects a cycle and a depth over `max_depth` (default 256) with a typed
  error (a fault of the calling module) and leaves the entity where it was. A corrupt hierarchy
  cannot be built, so propagation never has to defend against one. A parent despawned with plain
  `despawn` cannot be prevented, so the hierarchy step detaches its orphans (they become roots,
  with a warning) using pragma_ecs despawn detection (integration.md E4), or until it lands by
  checking every `Parent` each frame.
- **Propagation** is an exclusive step at the end of `PostUpdate` (and optionally after
  `FixedUpdate`, for fixed-step systems that need fresh globals). It works from what changed,
  not from the roots:
  1. collect the entities whose `Transform` or `Parent` changed since the last propagation
     (`Changed<T>` through a `Query` the step keeps, which tracks its own last run), and drop
     those that have a changed ancestor;
  2. for each remaining entity, its parent's `GlobalTransform` is current (it did not change, or
     it was recomputed earlier at a smaller depth), so its subtree is recomputed from there;
     subtrees are independent and computed in parallel into a scratch buffer, each walked
     iteratively (no recursion, no stack growth with depth);
  3. the results are written back in a fixed order.
  A static level costs nothing; a moving character costs its own subtree. The order of
  computation never changes the result, so propagation is deterministic on any worker count.
- **Large worlds.** To be replaced by places in `f64` after a measurement (DECISIONS #55); not built. The
  earlier design: `f32` positions with a **floating origin**: a `WorldOrigin` resource moves in
  whole cells when the focus entity leaves a cell; roots are rebased in one exclusive step, and
  the shift is published as an event that the physics and renderer integration modules turn
  into their components' own shift commands (integration.md §2). `f64` transforms are a growth
  path.
- **Math types** are `pragma_math`'s (`Vec3`, `Quat`, `Affine3`), from git until it is published,
  re-exported as `pragma_runtime_transform::math` (DECISIONS #22, #47).
- **As built (E1, DECISIONS #47):** systems send `HierarchyCommand` events, applied by the
  transform module's step at the end of the phase they were sent in (one cursor shared by the
  steps of every phase); code with the world calls `set_parent` / `remove_parent` /
  `despawn_recursive`; rejections are `HierarchyError`s, published as `HierarchyEvent::Rejected`
  and recorded as faults of `pragma.transform`. Propagation inserts a missing
  `GlobalTransform`, writes only changed values (so `Changed<GlobalTransform>` means moved), and
  treats an entity without `Transform` as non-spatial (its children are placed like roots).

## 9. App states (M3, DECISIONS #25)

```rust
#[derive(State)] enum Game { Boot, Loading, Menu, Playing, Paused }
app.state::<Game>(Game::Boot)?;
app.on_enter(Game::Loading, "game/start_loading", start_loading)?;
app.add_system_to(Update, "game/combat", combat, |c| c.run_in(Game::Playing))?;
// any system: next_state.set(Game::Menu) — applied in First of the next frame
```

- Transitions are requested through `NextState<S>` and applied in `First`, one per state type per
  frame, in a fixed order: the `on_exit` schedule of the old state, then `on_enter` of the new one
  (both small schedules run in `First`).
- `run_in(state)` does not add a condition to the system: at a transition the runtime enables or
  disables the systems tagged with that state (the same per-system enable flag as quarantine,
  §11.1). A disabled system keeps its place, order and access, so every phase stays the same
  validated graph in every state and is never rebuilt.
- States nest by type (a `Loading` sub-state inside `Playing`); there is no global stack, and the
  UI's screen stack (UI #45) is a separate, UI-level concept.

## 10. Scenes and prefabs (M4, DECISIONS #23, #24)

- **Type registry** (`pragma_runtime_reflect`, E3, DECISIONS #50). A component type that can
  appear in a scene is `Reflect` (derived) and registered with a stable name
  (`"game.Health"`) and a version; migrations (`v1 → v2 → v3`) come with M4. Registration is
  part of a module's `build` (`TypeRegistry::update`). The same registry serves the editor's
  inspector and the UI property grid: field enumeration with metadata (ranges, step, hidden,
  read-only, units, color), values as plain data (`Value`), typed and dynamic access by field
  path, and the components of an entity by name (`components_of`, `read_field`,
  `write_field`, which returns the old value for undo). Components are reached through
  monomorphized `World::get`/`get_mut`/`insert`/`remove`, so no dynamic ECS API is needed.
- **Scene data** is a list of entities with component values and hierarchy, addressed by
  scene-local ids. Two encodings over one data model (serde, pure Rust): a **text** encoding for
  version control and hand editing, a **binary** one for shipping and fast loads; both carry a
  format version and per-type versions.
- **Instantiation** is an exclusive step at a phase boundary with **entity remapping** (scene-local
  id → new `Entity`, allocated in the scene's order), so instancing the same scene twice never
  collides and the result is deterministic; the hierarchy is set through hierarchy commands, so
  a scene cannot introduce a cycle either.
- **Prefabs** are scenes with overrides (a property path + value) and nesting, resolved before
  instantiation; a cycle of prefabs is a load error.
- **Prefab links** (planned, M4b, DECISIONS #54). Today the copy is flattened and the link is lost
  after loading. The plan: a *scene* is a level and a *prefab* is a reusable object, stored as a scene
  with one root. Each copy in the world remembers its prefab and which prefab entity each of its
  entities came from; everything else about the entities stays ordinary, so systems and queries do
  not know about prefabs and pay nothing for them. A value of a copy that differs through an
  edit is its own (an override); the rest follows the prefab. With nested prefabs the outermost level
  that sets a value wins. Saving writes link and overrides. A changed prefab is applied to its copies
  by an exclusive step in a fixed order, all or nothing. Unlinking removes the record and leaves
  plain entities.
- **Untrusted input** (mods, downloaded levels, a corrupt file): limits on entity count, depth,
  string and array sizes, total bytes; every value validated by its type's deserializer; an
  unknown component type is kept as an opaque, round-trippable blob with a warning, so a scene
  written by a newer game or a missing module loads instead of failing.
- **Loading is asynchronous:** bytes come from the assets component (or a file through the
  executor's blocking pool), parsing runs on the pool, and the parsed `Scene` enters the next
  frame through `FrameInput` (§13). A failed load is a `Fault` for that scene only.
- **Snapshots.** The same machinery saves a world (or the subset of registered types) into a
  snapshot: save games, checkpoints for recovery (fault-tolerance §3.7), and the starting point
  of replays (§13).

## 11. The supervisor (M2, DECISIONS #16–#20)

Fault tolerance is a mandatory property of every pragma component; the runtime is where faults
that a component reports become decisions. The full model is in
[fault-tolerance.md](fault-tolerance.md); the mechanisms:

### 11.1 Containment units

```
system / exclusive step / render task  ⊂  module  ⊂  app
```

- A **system** that returns an error or panics: `pragma_ecs` stops the systems ordered after it in
  that schedule run and discards its commands (ecs §4); the runtime attributes the fault to the
  module through the system table and records it. `Schedule::run` returns only the error of the
  first failed system (by registration); reporting every failure of a run is an addition
  requested from pragma_ecs (integration.md §2.1); until it lands, the other failures of the
  same run are counted, not named.
- A **module** accumulates faults in a **circuit breaker**: `N` faults within `W` frames
  (defaults 3 in 120) open it. An open breaker on an **optional** module **quarantines** it:
  its systems, exclusive steps and render tasks are disabled; its required dependents too; its
  resources stay, so a later retry finds its state. On an **essential** module it starts
  recovery (§11.2).
- **Disabling never rebuilds a schedule.** Removing a system would break the `after`/`before`
  edges other systems name, and transitive orders through it; a disabled system instead stays
  in the graph as a no-op. This needs a per-system enable flag in `pragma_ecs` (integration.md
  §2.1, a prerequisite of M2). The fallback, if it cannot land: rebuild the phase with an inert
  stand-in of the same name, the same edges and no access (edges preserved, so no new
  ambiguity), at the cost of resetting the state of the phase's systems (event cursors, change
  ticks); recorded as a degradation.
- A **component** fault reported through its own channel (renderer `FrameReport`, physics
  `PhysicsHealth`, UI report) is forwarded by the integration module as a `Fault` with the
  component's own recovery already applied (renderer quarantines a feature, physics rolls back a
  step); the supervisor only escalates when the component cannot recover.

### 11.2 Recovery policies

| Policy | What happens |
|---|---|
| `Retry { backoff }` | `recover` (default: `stop` + `start`) after 1, 2, 4… frames, up to a limit |
| `Quarantine` | disable the module; the game continues without it; `retry_module` re-enables |
| `Degrade(level)` | ask the module to lower its quality level (§11.5) |
| `SafeMode` | stop all modules, start again with optional ones off and settings at defaults |
| `Shutdown` | orderly stop with a crash report (§11.6) |

The policy per module is configurable; defaults: optional → `Quarantine`, essential →
`Retry` ×3, then `Shutdown`. Every decision is recorded in the report with its reason and in the
frame record as a `ControlEvent` (§13).

### 11.3 Transactional application of decisions

The supervisor acts only in `Last` (or at a phase boundary for a phase that failed), never in
the middle of a phase: the world is between sync points, every applied command is complete, so
a quarantine or a restart never sees half a frame. `recover` runs on the main thread in `Last`;
a slow one delays that frame and is watched by the hang monitor.

### 11.4 Hangs (DECISIONS #18)

- The frame loop writes a **heartbeat** (frame index, phase or step, start time) to atomics at
  every phase boundary, before and after every exclusive step, render task and module callback.
- The **hang monitor** is one small thread, active from `start` to the end of shutdown, that
  wakes every 100 ms and compares the heartbeat with the **wall clock** (not the app's `Clock`,
  so a `ManualClock` does not hide a hang). A phase over `hang_warn` (default 2 s) produces one
  warning naming the phase; over `hang_fatal` (default 30 s, `None` to disable for debugging) it
  writes a crash report and, by policy, ends the process. Rust cannot safely cancel a running
  thread, so for a true hang a diagnosed exit is the only honest recovery; the monitor makes sure
  it is never a silent freeze.
- **Naming the systems in flight** needs to read, from the monitor's thread, which task each
  pool thread runs. pragma.core has per-thread task cells only in debug builds (its watchdog,
  pragma.core #29); making them available in release behind a setting is requested upstream
  (integration.md §2.2). Until then a release report names the phase, and debug builds also get
  pragma.core's own watchdog warnings.

### 11.5 Budgets and degradation

- Every phase, exclusive step, render task and module has measured time per frame; a module's
  **budget** is a setting. Exceeding it for `K` frames raises a `Degradation` request to the
  module (`Degradation::Lower`), which maps it to its own quality ladder (renderer presets,
  physics substeps, audio voices, UI animation). Headroom for `K'` frames raises it back.
  Hysteresis on both thresholds; never oscillates.
- Out-of-memory errors from any component are faults of that module; the module degrades
  (`Degradation::FreeMemory`, caches trimmed) or is quarantined if it repeats. Unbounded growth is
  prevented at the source: every queue the runtime owns has a capacity, and overflow is a
  reported fault, not a reallocation in a frame.
- Decisions driven by time or memory are machine-local; they are recorded as `ControlEvent`s so a
  replay reproduces them (§13).

### 11.6 Crash reports and shutdown (DECISIONS #20, #32)

- **Panic hook.** One process-wide hook, installed by the first app that enables it
  (`AppConfig::crash_handler`, on by default in runners, off in `TestApp` so parallel tests do not
  fight over it), chaining the previous one. It writes a crash report: thread,
  `pragma_core::current_task` label chain (allocation-free, pragma.core #28), frame index and
  phase from the heartbeat, module states, the last warnings from a fixed ring, settings hash,
  build info, and `std::backtrace::Backtrace`. The report buffer is reserved at start, so writing
  the common parts does not depend on a working allocator. With `panic = "abort"` the hook still
  runs before the abort.
- **Where files go.** Crash reports, the sentinel, settings and recovery snapshots live under
  `AppConfig::data_dir`, given by the game or by the platform integration module (which knows
  the OS's per-user directory); the default is `./data` next to the executable. The runtime
  itself stays free of platform code.
- **Dirty-shutdown sentinel.** A marker file is created at start and removed on an orderly
  stop. If it is found at the next start, the previous run did not stop in order: the runtime
  counts consecutive such runs and, after 2 (setting), starts in **safe mode** (optional modules
  off, settings at defaults) and says so in the first report.
- Native crashes (access violations in drivers, stack overflow) cannot be caught without
  `unsafe` signal/SEH handlers (DECISIONS #6); the sentinel still detects them and the next start
  still reacts. A platform crash handler is a growth path in pragma.component-platform.
- **Shutdown** stops modules in reverse order on the main thread. A `stop` cannot be cancelled
  either: over `stop_timeout` (default 5 s) the monitor writes a report, and over
  `stop_timeout_fatal` (default 15 s) it ends the process with the sentinel left in place, so a
  hung driver can never keep a closed game alive. Then the executor and the pool are dropped
  (pragma.core drains or cancels by configuration) and the sentinel is removed.

## 12. Settings (M5, DECISIONS #27)

- Modules **declare** settings at `build`: name (`"render.shadows.quality"`), type, default,
  range or variants, description, and an apply policy: `Live` (applied in the next `First`),
  `OnRestart` (the module is restarted through `recover` at a sync point) or `NextStart`.
- **Layers**, lowest first: declared defaults < the game's config < the user's file <
  command line < changes at run time. The effective value and the layer it came from are both
  visible (for a settings menu and for bug reports).
- **Validation never fails the game:** a value out of range, of the wrong type or unparsable is
  rejected with a warning, and the previous (ultimately the default) value stays. A corrupt
  settings file is renamed aside and replaced by defaults.
- Changes enter through `FrameInput` and are applied in `First`, so every system of a frame sees
  one consistent set and replays see the same changes; the user file is written atomically
  (write to a temporary file, then rename).

## 13. Determinism, record and replay (M1, M4, DECISIONS #28)

**Contract:** given the same initial world (a scene or snapshot) and the same sequence of
`FrameInput`, the runtime produces bit-identical world hashes after every frame on 1, 2 and N
workers, in `Sequential` and `Pipelined` modes, on Windows and Linux.

- The runtime adds no nondeterminism inside a frame: fixed phase order, stable module order,
  `pragma_ecs` schedules (conflicts always ordered), no clock reads in systems, no `HashMap`
  iteration in logic.
- **What is nondeterministic is recorded, not avoided.** Everything that depends on the machine
  enters through `FrameInput` at the frame where it was observed:
  - the measured time;
  - completed async results (loads, parsed scenes), in the order of their request ids within the
    frame — a slow request never holds back later ones;
  - `ControlEvent`s: supervisor decisions caused by time, memory, hangs or component faults
    (quarantine, degrade, recover), settings changes, state requests from tools.
  Decisions caused by the frame's own content (a system that fails on these inputs) are
  recomputed identically and need no record.
- **Recording** writes every `FrameInput` to a bounded ring in memory, optionally a file; async
  results are recorded by id and content hash, and replay loads the same content. With a starting
  snapshot this reproduces a session exactly. A crash report carries the last seconds of input.
- **Replay** feeds recorded `FrameInput` through `ManualClock`; `TestApp` compares hashes against
  golden files in CI.
- Components keep their own contracts (renderer #42, physics #8, UI #31); the runtime's hash
  covers the world, and integration modules may add their component's hash.

## 14. Runners and platforms (M1 headless, M6 runner hook; DECISIONS #36)

- A **runner** owns the loop: it builds `FrameInput` (reads the clock, pumps events, collects
  ready async results) and calls `app.frame(input)`. `HeadlessRunner` (a number of frames, until
  exit, or as fast as possible with a manual clock) is in the app crate and is what tests,
  servers and CI use.
- The **platform runner** lives in pragma.engine (`pragma_engine_platform`, DECISIONS #36); the
  runtime provides the runner hook it needs (M6). It drives frames from the OS
  event loop of pragma.component-platform on the main thread, turns window events into
  `FrameInput`, maps focus/minimize to `suspend`/`resume`, and provides `data_dir`.
- **As built (E1, DECISIONS #48):** the `Runner` trait and `App::frame`; `FrameInput::events`
  carries the runner's own events of any type into the world's `Events<T>` before `First`;
  `ControlEvent::Suspend` / `Resume` / `Step(n)`; `Runner::data_dir`, applied by `App::run`
  before `start`, and the `DataDir` resource.
- Windows and Linux (x86_64), as the ecosystem. Nothing in the runtime crates is
  platform-specific: platform code belongs to pragma.component-platform.

## 15. Observability (M1, M5; DECISIONS #30)

- **`RuntimeReport`** (a world resource, rewritten in `Last`, no allocation): frame index and
  times, per-phase, per-step and per-module durations, fixed steps run and time dropped or
  carried, faults with their module, recovery taken and counters, module states, degradations,
  warnings in a bounded ring with stable codes.
- `tracing` spans per frame, phase and module (DEBUG), per system (TRACE); fields evaluated only
  when enabled, as pragma.core.
- The `puffin` feature: scopes for phases and steps; the runtime marks frames.
- `Health`: one summary value per module (`Ok`, `Degraded`, `Quarantined`, `Recovering`,
  `Failed`) for an in-game overlay or a server's health endpoint.

## 16. Verification

| Property | How it is checked | From |
|---|---|---|
| Module graph validation | unit + property tests against a naive topological oracle; fuzzing | M1, M8 |
| Deterministic frames | `runtime_sim` hashes on 1/2/N workers against golden files, both frame modes | M1, M7 |
| Events | an event written in any fixed step or phase is read exactly once by every reader, for 0..k fixed steps | M1 |
| Allocation-free frame | counting allocator test over a warm frame with all phases | M1 |
| Fixed step | property tests of the accumulator against an exact rational oracle for every policy | M1 |
| Fault handling | fault injection in `TestApp`: panicking and failing systems, exclusive steps and render tasks, failing `start` and `recover`, hung phase, OOM; asserts the supervisor's action and the report | M2 |
| Crash path | a child process that panics, aborts, hangs in a phase and in `stop`; the report, the sentinel and safe mode are checked | M2 |
| Replay of decisions | a run with machine-local faults replayed from its record gives the same hashes | M2, M4 |
| Transforms | propagation against a sequential recursive oracle; random hierarchy commands never build a cycle | M3 |
| Scenes | round trip text ↔ binary ↔ world; migrations; fuzzing of both decoders with limits | M4, M8 |
| Settings | layering and validation property tests; corrupt files | M5 |
| Soak | hours of `runtime_sim` with random faults injected; no leaks, no growth in memory | M8 |
| Performance | criterion benches, A/B bench gate (as pragma.core #34) | M8 |
| API | `cargo semver-checks` from 1.0 | M8 |

## 17. Performance rules

Targets and methodology are in [performance.md](performance.md).

- Nothing per frame that can be done at `build`/`start`: schedules, tables, buffers.
- O(changes), not O(world): extraction, propagation, hierarchy changes, writebacks.
- No locks on the frame path beyond the ones the graph proves uncontended (pragma.core #22); no
  waiting on the frame thread for I/O (loads are async, results enter through `FrameInput`).
- The pool does all parallel work; the runtime never spawns threads per task.
- Exclusive steps are few and coarse; anything that fits a system is a system.
- Every hot path has a benchmark before it is optimized; every optimization comes with an A/B
  measurement in `DECISIONS.md`, as in pragma.core.

## 18. Growth paths

- **Scripting and mods** over a sandboxed, pure-Rust interpreter or WebAssembly runtime as a
  module, with the same fault containment (a script is a module; its faults quarantine it).
- **Networking**: a module that owns `Strict` fixed step, input delay or rollback from snapshots
  (§10) and replays (§13).
- **Server builds**: headless runner, no renderer/audio modules, `Unlimited` or `Target` pacing.
- **Editor** (pragma.component-editor): runs the runtime in edit mode (simulation phases
  disabled, `PostUpdate`/`Extract`/render stage on) and reads and writes scenes through the
  registry.
- **`f64` transforms** and per-region origins for very large worlds: now the direction for M3 (DECISIONS #55).
- **Custom phases**, if a real game needs one, by a new decision (#11).
- **Hot-reloadable game code** stays out (needs dynamic libraries, DECISIONS #9).
