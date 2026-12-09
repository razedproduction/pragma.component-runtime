# Architecture

Status: **design** (M0). Nothing below is implemented yet except the crate layout and
`RuntimeError`; each section names the milestone that implements it (`docs/roadmap.md`). The
reasons are in `DECISIONS.md`, the fault model in [fault-tolerance.md](fault-tolerance.md). API
sketches are illustrative: names and signatures are settled in the milestone that implements
them and recorded there.

The goals, in order of priority when they conflict:

1. **Fault tolerance.** A failing system, a module that cannot start, a lost device, a corrupt
   scene or settings file, a hung task or a panic degrades the game or stops it in order, with a
   report; it never corrupts state silently, never hangs without a diagnosis and never loses the
   reason. The runtime is the place where the faults of every component are finally handled.
2. **Speed.** The runtime's own cost per frame is a few microseconds and allocates nothing in a
   steady state; everything parallel runs on the one pragma.core pool; simulation of frame N+1
   overlaps rendering of frame N.
3. **Composability.** An engine is a set of modules over one `World`. The built-in integrations
   (platform, input, assets, renderer, physics, audio, UI) are modules with exactly the access a
   third-party module has.
4. **The ecosystem's rules.** Pure Rust, no `unsafe`, no panics, typed errors, layered crates,
   determinism, every property checked in CI (as pragma.core, pragma_ecs and the other
   components).

## 1. Place in the stack

```
game                        gameplay modules and systems, content
pragma_runtime_<component>  integration modules: platform, input, assets,          (M6–M7)
                            renderer, physics, audio, ui
pragma_runtime              facade: features `transform`, `scene`                  <- this repository
  ├─ pragma_runtime_scene   type registry, scenes, prefabs, snapshots
  ├─ pragma_runtime_app     App, modules, frame loop, phases, fixed step, states, supervisor
  ├─ pragma_runtime_transform  transform hierarchy and propagation
  └─ pragma_runtime_core    errors, time, frame input, reports, faults, settings model
pragma_ecs (1.x)            World, components, queries, systems, schedules, commands, events
pragma_core (1.x)           thread pool, frame graph, async tasks
```

Every pragma component draws the same line: the window, the game loop, transforms, asset files,
"App/plugins" are *the engine's* decisions (pragma.core #1, pragma_ecs #1, renderer #1, audio,
UI #1, physics #1 names this repository for the transform hierarchy). **This component is that
engine layer.** It owns no rendering, physics or audio algorithms; it owns the order in which
they run, the data they exchange and what happens when one of them fails.

The runtime is the one place that **creates** the pragma.core `ThreadPool` and `Executor`
(DECISIONS #2). Components receive them; nothing else in the process starts a pool. The only
thread the runtime starts besides the pool is the hang monitor (§11.4, DECISIONS #18).

## 2. Crates and layers

| Layer | Crate | Contents |
|---|---|---|
| 0 | `pragma_runtime_core` | `RuntimeError`; the `Module` trait and its context traits; `Clock`, `SystemClock`, `ManualClock`, `FrameTime`; `FrameInput`; `RuntimeReport`, `Fault`, `Health`, `Degradation`, warning codes; the settings model; re-exports `pragma_core`, `pragma_ecs` |
| 1 | `pragma_runtime_app` | `App`, `AppBuilder`, `Module` and the module graph, phases and their schedules, the frame loop, fixed step, frame pacing, pipelined frames, app states, runners, the supervisor, the hang monitor, crash reports |
| 1 | `pragma_runtime_transform` | `Transform`, `GlobalTransform`, `Parent`, `Children`, hierarchy commands, propagation systems, floating origin, `TransformModule` |
| 2 | `pragma_runtime_scene` | `TypeRegistry`, `Scene` data, text and binary encodings, migrations, prefabs, instantiation with entity remapping, snapshots, `SceneModule` |
| 3 | `pragma_runtime_test` | `TestApp`: headless deterministic frames, scripted input, world hashes, worker-count comparison, fault injection |
| 4 | `pragma_runtime` | facade: re-exports, prelude, features |
| 5 | `pragma_runtime_<component>` | integration modules, one per component (DECISIONS #8) |

**The module rule** (DECISIONS #9). The `Module` trait and its context traits (`BuildCx`,
`StartCx`, `StopCx`) live in `pragma_runtime_core`; the app is their only implementor. So the
layer-1 crates stay siblings — `TransformModule` ships in the transform crate without depending
on the app — and a third-party module depends on `pragma_runtime_core` alone, with exactly the
access the built-in modules have.

All crates share one version (lockstep, internal dependencies `=X.Y.Z`); users depend on the
facade, integration modules on the crates they need.

## 3. The application and modules (M1, DECISIONS #9, #10)

```rust
// Sketch (M1).
let mut app = App::builder(AppConfig::default())       // pool, executor, World, settings
    .module(TransformModule::default())?
    .module(PhysicsModule::new(PhysicsConfig::default()))?   // pragma_runtime_physics
    .module(RenderModule::new(render_config))?               // pragma_runtime_renderer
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
    /// Registration: systems into phases, resources, events, settings, scene types. No I/O.
    fn build(&mut self, cx: &mut dyn BuildCx) -> Result<(), RuntimeError>;
    /// Acquisition: devices, files, network. May fail; may be retried by the supervisor.
    fn start(&mut self, cx: &mut dyn StartCx) -> Result<(), RuntimeError> { Ok(()) }
    /// Recovery after a fault the module reported (device lost, …). Default: stop + start.
    fn recover(&mut self, cx: &mut dyn StartCx, fault: &Fault) -> Result<Recovered, RuntimeError>;
    /// Release, in reverse dependency order; bounded by the stop timeout.
    fn stop(&mut self, cx: &mut dyn StopCx) -> Result<(), RuntimeError> { Ok(()) }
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
  (`"pragma.physics/step"`); the runtime keeps a table from every system to its module, so a
  failure anywhere in a frame is attributed to a module without parsing strings at run time.
- **Optional dependencies.** `Dependency::optional("pragma.audio")` orders the module after
  audio if audio is present and keeps it alive if audio is quarantined; a required dependency
  that is quarantined quarantines its dependents (the closure is computed once per graph).

### 3.1 Lifecycle

```
Created ─build─► Built ─start─► Running ◄──resume── Suspended
                   │              │  ▲    ──suspend─►
                   │              │  └── recover (supervisor) ──┐
                   │              ▼                             │
                   └─────────► Stopping ─► Stopped        Degraded/SafeMode
```

- `build` runs every module's `build` in graph order, then builds every phase schedule
  (`pragma_ecs` rejects conflicting systems without an order with `AmbiguousOrder`, which maps to
  `RuntimeError::Schedule { phase, .. }`). Nothing is acquired yet, so a failing `build` leaves
  nothing to release.
- `start` runs every module's `start` in graph order. A failure of an essential module stops the
  ones already started in reverse order and returns the error; a failure of an optional one
  quarantines it (and its required dependents) and the app runs without it, with a `Fault` in
  the first report.
- `Suspended` (the window minimized, the app in the background): rendering and audio output stop,
  the simulation either pauses (default) or runs at a reduced rate (setting); no busy loop.
- Shutdown (§11.6) always runs `stop` in reverse order, each bounded by a timeout.

## 4. The world and data flow (DECISIONS #7, #29)

- **One `pragma_ecs::World`** holds the engine's state: entities with components, and resources
  (time, settings, input state, reports, component handles). The app owns it and lends it to
  each phase's schedule.
- **Components that do not know the ECS** (renderer, physics, audio, UI are ECS-agnostic by their
  own decisions) are wrapped by integration modules. The pattern is always the same:
  1. gameplay systems write ECS components and events;
  2. the module's *extract/command* system translates changes (`Changed<T>`, `Added<T>`,
     removals) into the component's command queue (`SceneCommands`, `PhysicsCommands`,
     `UiCommands`, …) — O(changes), never O(world);
  3. the component runs (as a task of the pool);
  4. the module's *writeback* system reads the component's output (`PhysicsFrame`, `UiOutput`,
     reports) and writes ECS components (poses → `Transform`) and events (contacts → events).
- **No callbacks across components.** Events are `pragma_ecs` events (two-buffer, read by
  cursors, published at sync points in a fixed order); commands are queues. A global callback
  bus would make order depend on registration and threads; queues keep frames deterministic and
  faults attributable.

## 5. The frame (M1, DECISIONS #11)

A frame is a fixed sequence of **phases**. Each phase is one `pragma_ecs::Schedule` built once;
inside a phase, systems run in parallel on the pool wherever their access allows, ordered by
`before`/`after` where they conflict. Between phases there is a sync point: deferred commands are
applied and events published.

```
 main thread (runner)                     pool (through the phase schedules)
 ────────────────────                     ───────────────────────────────────────────────────
 0. pump      platform events, input → FrameInput           (runner; OS needs the main thread)
 1. First     time advance, state transitions, async results, hot reload, settings apply
 2. PreUpdate input mapping → actions, commands from the network and tools
 3. Fixed     0..k × FixedUpdate (accumulator, §7): physics, deterministic gameplay
 4. Update    variable-rate gameplay, AI, animation
 5. PostUpdate  transform propagation (§8), writebacks, constraints on the result
 6. Extract   build component command queues from the world (renderer, audio, UI)
 7. Render    the renderer's frame, audio update, UI output     (overlaps the next frame, §5.1)
 8. Last      RuntimeReport, supervisor decisions, pacing (§5.2)
```

- **Fixed list, ordered contents.** Modules add systems to phases; they cannot add phases
  (DECISIONS #11). A fixed list keeps every engine built on the runtime understandable by
  reading one table, and lets integration modules rely on what has happened before them
  (transforms are propagated before Extract, in every game). Ordering inside a phase uses
  `pragma_ecs` ordering and named system sets.
- **`FrameInput` is the only way in.** Everything external — the frame's real time, platform
  events, input, completed async loads, network packets — enters the frame as data in
  `FrameInput` at step 0, so a frame is a function of `(World, FrameInput)` (§13).
- **Allocation-free.** Schedules, phase lists, the system→module table, report buffers and
  the fixed-step state are built at `build`/`start` and reused; a steady-state frame allocates
  nothing in runtime code (checked with a counting allocator, as pragma.core's `tests/alloc.rs`).
- **The runtime's own cost** is the schedule runs plus bookkeeping; the target is ≤ 20 µs per
  frame for an empty app with all phases on 8 cores (roadmap M1 measures it, a bench gate
  guards it from M8).

### 5.1 Pipelined frames (M7, DECISIONS #14)

```
frame N     First … PostUpdate  Extract ┐
                                        └► Render N  (pool task)
frame N+1                 First … PostUpdate  Extract ┐   ← runs while Render N runs
                                                      └► Render N+1
```

- `FrameMode::Sequential` (default until M7 ships, simplest to debug): Render runs after Extract
  in the same frame.
- `FrameMode::Pipelined`: Extract moves everything Render needs out of the world into
  `Send` command buffers (renderer `SceneCommands`, UI meshes, audio commands); Render N then
  runs as one side of `pool.join` while simulation N+1 runs as the other. Rendering never reads
  the world, so there is nothing to lock and the overlap cannot change the simulation (the
  determinism suite runs both modes). One frame of latency is the documented cost; input
  latency-sensitive games stay sequential.
- A Render that fails (device lost) is reported in the next frame's `Last`, where the
  supervisor handles it (§11).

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
pub struct FixedTime { pub step: Tick, pub dt: Duration, pub alpha: f32, pub overstep: Duration }
```

- **Systems never read a clock.** Time comes from `FrameTime`/`FixedTime`; the clock is read once
  per frame by the runner into `FrameInput`. This is what makes replays exact and lets a test run
  a minute of game in milliseconds.
- **`max_delta` (default 250 ms)** clamps a long frame (a breakpoint, a loading hitch, a laptop
  waking up) so the game does not jump; the clamped time is counted in the report.
- Durations are integer nanoseconds (`Duration`), never accumulated `f32` seconds; `f32`
  seconds are derived per frame for convenience.

## 7. Fixed step (M1, DECISIONS #12)

```
acc += delta
k = 0
while acc >= dt and k < max_steps_per_frame:  run FixedUpdate; acc -= dt; step += 1; k += 1
if acc >= dt: overrun policy
alpha = acc / dt     // FixedTime::alpha, for interpolation in PostUpdate/Extract
```

| Overrun policy | Behavior | For |
|---|---|---|
| `DropTime` (default) | the remainder above one `dt` is dropped and counted | single-player games: no spiral of death |
| `SlowDown` | the virtual clock is slowed by the overrun (time scale < 1 until it catches up) | simulations where dropping time is visible |
| `Strict` | nothing is dropped; the step index is the clock and the overrun is reported | networked lockstep and rollback (physics #46, #47): catching up is the network layer's decision |

- `dt` defaults to 1/60 s and is a setting; physics' own fixed step (physics §3.3) is driven
  by this loop through the physics integration module, so there is one accumulator per app,
  not one per component.
- The fixed phase is `FixedUpdate` only; per-step input is the input of the frame (or, in
  `Strict`, the input recorded for that step index).
- **Interpolation.** Bodies or entities flagged `Interpolate` keep their previous and current
  `GlobalTransform`; Extract blends them with `alpha`, so rendering is smooth at any display
  rate (§8).

## 8. Transforms (M3, DECISIONS #21, #22)

```rust
pub struct Transform { pub translation: Vec3, pub rotation: Quat, pub scale: Vec3 }  // local
pub struct GlobalTransform(Affine3);                                                 // derived
pub struct Parent(Entity);  pub struct Children(SmallList<Entity>);                  // hierarchy
```

- **The hierarchy changes only through commands** (`set_parent`, `remove_parent`,
  `despawn_recursive`) applied at sync points. `set_parent` rejects a cycle and a depth over
  `max_depth` (default 256) with a typed error and leaves the entity where it was — a corrupt
  hierarchy cannot be built, so propagation never has to defend against one.
- **Propagation** runs in `PostUpdate` (and once more after `FixedUpdate` when a fixed-step
  system needs fresh globals, opt-in). Roots are processed in parallel with
  `parallel_for` over the root list in a fixed order; each subtree is walked iteratively (no
  recursion, no stack growth with depth). A subtree whose root has neither a changed
  `Transform` nor a changed `Parent` is skipped: a static level costs a scan of roots, not of
  every entity.
- **Large worlds.** `f32` positions with a **floating origin**: a `WorldOrigin` resource moves in
  whole cells when the focus entity leaves a cell; roots are rebased in one system, and the
  shift is published as an event that physics and the renderer integration apply too. An `f64`
  transform mode is a growth path (physics already plans `f64` builds).
- **Math types** are `pragma_math` once pragma.component-math ships; until then a private `math`
  module with the same names keeps every public signature in one place (as physics #7), so the
  switch is mechanical (DECISIONS #22).

## 9. App states (M3, DECISIONS #25)

```rust
#[derive(State)] enum Game { Boot, Loading, Menu, Playing, Paused }
app.state::<Game>(Game::Boot)?;
app.on_enter(Game::Loading, "game/start_loading", start_loading)?;
app.add_system_to(Update, "game/combat", combat, |c| c.run_in(Game::Playing))?;
// any system: next_state.set(Game::Menu) — applied in First of the next frame
```

- Transitions are requested through `NextState<S>` and applied in `First`, one per state type per
  frame, in a fixed order: `on_exit` schedules of the old state, then `on_enter` of the new one.
- `run_in(state)` is a condition evaluated once per phase run (a resource read), not per entity;
  a skipped system keeps its order and access, so the schedule stays the same graph in every
  state and is built once.
- States nest by type (a `Loading` sub-state inside `Playing`); there is no global stack, and the
  UI's screen stack (ui #45) is a separate, UI-level concept.

## 10. Scenes and prefabs (M4, DECISIONS #23, #24)

- **Type registry.** A component type that can appear in a scene is registered with a stable
  name (`"game.Health"`), a version, a serializer and an ordered list of migrations
  (`v1 → v2 → v3`). Registration is part of a module's `build`.
- **Scene data** is a list of entities with component values and hierarchy, addressed by
  scene-local ids. Two encodings over one data model (serde, pure Rust): a **text** encoding for
  version control and hand editing, a **binary** one for shipping and fast loads; both carry a
  format version and per-type versions.
- **Instantiation** goes through `pragma_ecs` commands with **entity remapping** (scene-local id →
  new `Entity`), so instancing the same scene twice never collides and the result is
  deterministic (ids are allocated at the sync point in a fixed order).
- **Prefabs** are scenes with overrides (a property path + value) and nesting, resolved before
  instantiation; a cycle of prefabs is a load error.
- **Untrusted input** (mods, downloaded levels, a corrupt file): limits on entity count, depth,
  string and array sizes, total bytes; every value validated by its type's deserializer; an
  unknown component type is kept as an opaque, round-trippable blob with a warning, so a scene
  written by a newer game or a missing module loads instead of failing.
- **Loading is asynchronous:** bytes come from the assets component (or a file through the
  executor's blocking pool), parsing runs on the pool, and the parsed `Scene` is instantiated at
  the next sync point. A failed load is a `Fault` for that scene only.
- **Snapshots.** The same machinery saves a world (or the subset of registered types) into a
  snapshot: save games, checkpoints for recovery (fault-tolerance §3.7), and the starting point
  of replays (§13).

## 11. The supervisor (M2, DECISIONS #16–#20)

Fault tolerance is a mandatory property of every pragma component; the runtime is where faults
that a component reports become decisions. The full model is in
[fault-tolerance.md](fault-tolerance.md); the mechanisms:

### 11.1 Containment units

```
system  ⊂  module  ⊂  app
```

- A **system** that returns an error or panics: `pragma_ecs` stops the systems ordered after it in
  that phase run and discards its commands (ecs §4); the runtime attributes the fault to the
  module through the system table and records it.
- A **module** accumulates faults in a **circuit breaker**: `N` faults within `W` frames
  (defaults 3 in 120) open it. An open breaker on an **optional** module **quarantines** it:
  its systems are disabled in every phase (the schedules are rebuilt without them once, off the
  hot path), its required dependents too; its resources stay, so a later retry finds its state.
  On an **essential** module it starts recovery (§11.2).
- A **component** fault reported through its own channel (renderer `FrameReport`, physics
  `PhysicsHealth`, UI report) is forwarded by the integration module as a `Fault` with the
  component's recovery already applied (renderer quarantines a feature, physics rolls back a
  step); the supervisor only escalates when the component cannot recover.

### 11.2 Recovery policies

| Policy | What happens |
|---|---|
| `Retry { backoff }` | `recover` (default: `stop` + `start`) after 1, 2, 4… frames, up to a limit |
| `Quarantine` | disable the module; the game continues without it; `retry_module` re-enables |
| `Degrade(level)` | ask the module to lower its quality level (§11.5) |
| `SafeMode` | restart the app's modules with optional ones off and settings reset to defaults |
| `Shutdown` | orderly stop with a crash report (§11.6) |

The policy per module is configurable; defaults: optional → `Quarantine`, essential →
`Retry` ×3, then `Shutdown`. Every decision is recorded in the report with its reason.

### 11.3 Transactional application of faults

The supervisor acts only in `Last` (or at a phase boundary for a phase that failed), never in
the middle of a phase: the world is between sync points, every applied command is complete, so
a quarantine or a restart never sees half a frame.

### 11.4 Hangs (DECISIONS #18)

- The frame loop writes a **heartbeat** (frame index, phase, start time) to atomics in `First`,
  at every phase boundary and in `Last`; systems wrapped by the runtime record the system
  running on each pool thread into a per-thread slot (one store, no allocation).
- The **hang monitor** is one small thread that wakes every 100 ms and compares the heartbeat
  with the clock. A phase over `hang_warn` (default 2 s) produces one warning naming the phase
  and the systems in flight; over `hang_fatal` (default 30 s, `None` to disable for debugging)
  it writes a crash report and, by policy, aborts the process. Rust cannot safely cancel a
  running thread, so for a true hang an orderly report plus abort is the only honest recovery;
  the monitor makes sure it is never a silent freeze.

### 11.5 Budgets and degradation

- Every phase and every module has measured time per frame (from the system timings the
  runtime already collects); a module's **budget** is a setting. Exceeding it for `K` frames
  raises a `Degradation` request to the module (`Degradation::Lower`), which maps it to its own
  quality ladder (renderer presets, physics substeps, audio voices, UI animation). Recovering
  headroom for `K'` frames raises it back. Never oscillates: hysteresis on both thresholds.
- Out-of-memory errors from any component are faults of that module; the module degrades
  (frees caches) or is quarantined. Unbounded growth is prevented at the source: every
  queue the runtime owns has a capacity, and overflow is a reported fault, not a reallocation
  in a frame.

### 11.6 Crash reports and shutdown (DECISIONS #20, #32)

- **Panic hook.** The runtime installs a hook (chaining the previous one) that writes a crash
  report: thread, `pragma_core::current_task` label chain (allocation-free, pragma.core #28),
  frame index and phase from the heartbeat, module states, the last warnings from a fixed ring,
  settings hash, build info, and `std::backtrace::Backtrace`. The report buffer is reserved at
  start, so writing it does not depend on a working allocator for the common parts. With
  `panic = "abort"` the hook still runs before the abort.
- **Dirty-shutdown sentinel.** A marker file is created at start and removed on an orderly
  stop. If it is found at the next start, the previous run crashed: the runtime counts
  consecutive crashes and, after 2 (setting), starts in **safe mode** (optional modules off,
  settings at defaults) and says so in the first report.
- Native crashes (access violations in drivers, stack overflow) cannot be caught without
  `unsafe` signal/SEH handlers (DECISIONS #6); the sentinel still detects them and the next start
  still reacts. A platform crash handler is a growth path in pragma.component-platform.
- **Shutdown** stops modules in reverse order, each `stop` bounded by `stop_timeout`
  (default 5 s, measured by the monitor); a module that exceeds it is reported and skipped. Then
  the executor and the pool are dropped (pragma.core drains or cancels by configuration).

## 12. Settings (M5, DECISIONS #27)

- Modules **declare** settings at `build`: name (`"render.shadows.quality"`), type, default,
  range or variants, description, and an apply policy: `Live` (next frame), `OnRestart`
  (the module is restarted by the supervisor at a sync point) or `NextStart`.
- **Layers**, lowest first: declared defaults < the game's config < the user's file <
  command line < changes at run time. The effective value and the layer it came from are both
  visible (for a settings menu and for bug reports).
- **Validation never fails the game:** a value out of range, of the wrong type or unparsable is
  rejected with a warning, and the previous (ultimately the default) value stays. A corrupt
  settings file is renamed aside and replaced by defaults.
- Changes are applied in `First`, so every system of a frame sees one consistent set; the user
  file is written atomically (write to a temporary file, then rename).

## 13. Determinism, record and replay (M1, M4, DECISIONS #28)

**Contract:** given the same initial world (a scene or snapshot) and the same sequence of
`FrameInput`, the runtime produces bit-identical world hashes after every frame on 1, 2 and N
workers, in `Sequential` and `Pipelined` modes, on Windows and Linux.

- The runtime adds no nondeterminism: fixed phase order, stable module order, `pragma_ecs`
  schedules (conflicts always ordered), no clock reads in systems, no `HashMap` iteration in
  logic, fixed-order application of async results (by request order, not completion order:
  a result that arrives early waits for its turn, as pragma.core's `frame_sim` does).
- **Recording** writes every `FrameInput` to a bounded stream (a ring in memory, optionally a
  file); with a starting snapshot it reproduces a session exactly. A crash report can carry the
  last seconds of input.
- **Replay** feeds recorded `FrameInput` through `ManualClock`; `TestApp` compares hashes against
  golden files in CI.
- Components keep their own contracts (renderer #42, physics #8, UI #31); the runtime's hash
  covers the world, and integration modules may add their component's hash.

## 14. Runners and platforms (M1 headless, M6 platform; DECISIONS #8)

- A **runner** owns the loop: it builds `FrameInput` (reads the clock, pumps events) and calls
  `app.frame(input)`. `HeadlessRunner` (a number of frames, until exit, or as fast as possible
  with a manual clock) is in the app crate and is what tests, servers and CI use.
- The **platform runner** lives in `pragma_runtime_platform` (M6): it drives frames from the OS
  event loop of pragma.component-platform on the main thread, turns window events into
  `FrameInput`, and maps focus/minimize to `suspend`/`resume`.
- Windows and Linux (x86_64), as the ecosystem. Nothing in the runtime crates is
  platform-specific: platform code belongs to pragma.component-platform.

## 15. Observability (M1, M5; DECISIONS #30)

- **`RuntimeReport`** (a world resource, rewritten in `Last`, no allocation): frame index and
  times, per-phase and per-module durations, fixed steps run and time dropped, faults with their
  module, recovery taken and counters, module states, degradations, warnings in a bounded ring
  with stable codes.
- `tracing` spans per frame, phase and module (DEBUG), per system (TRACE); fields evaluated only
  when enabled, as pragma.core.
- The `puffin` feature: scopes for phases and systems; the runtime marks frames.
- `Health`: one summary value per module (`Ok`, `Degraded`, `Quarantined`, `Recovering`,
  `Failed`) for an in-game overlay or a server's health endpoint.

## 16. Verification

| Property | How it is checked | From |
|---|---|---|
| Module graph validation | unit + property tests against a naive topological oracle; fuzzing | M1, M8 |
| Deterministic frames | `runtime_sim` hashes on 1/2/N workers against golden files, both frame modes | M1, M7 |
| Allocation-free frame | counting allocator test over a warm frame with all phases | M1 |
| Fixed step | property tests of the accumulator against an exact rational oracle for every policy | M1 |
| Fault handling | fault injection in `TestApp`: panicking and failing systems, failing `start`, failing `recover`, hung phase, OOM; asserts the supervisor's action and the report | M2 |
| Crash path | a child process that panics and aborts; the report and the sentinel are checked | M2 |
| Transforms | propagation against a sequential recursive oracle; random hierarchy commands never build a cycle | M3 |
| Scenes | round trip text ↔ binary ↔ world; migrations; fuzzing of both decoders with limits | M4, M8 |
| Settings | layering and validation property tests; corrupt files | M5 |
| Soak | hours of `runtime_sim` with random faults injected; no leaks, no growth in memory | M8 |
| Performance | criterion benches, A/B bench gate (as pragma.core #34) | M8 |
| API | `cargo semver-checks` from 1.0 | M8 |

## 17. Performance rules

- Nothing per frame that can be done at `build`/`start`: schedules, tables, buffers.
- O(changes), not O(world): extraction, propagation, hierarchy changes, writebacks.
- No locks on the frame path beyond the ones the graph proves uncontended (pragma.core #22); no
  waiting on the frame thread for I/O (loads are async, results polled in `First`).
- The pool does all parallel work; the runtime never spawns threads per task.
- Every hot path has a benchmark before it is optimized; every optimization comes with an A/B
  measurement in `DECISIONS.md`, as in pragma.core.

## 18. Growth paths

- **Scripting and mods** over a sandboxed, pure-Rust interpreter or WebAssembly runtime as a
  module, with the same fault containment (a script is a module; its faults quarantine it).
- **Networking**: a module that owns `Strict` fixed step, input delay or rollback from snapshots
  (§10) and replays (§13).
- **Server builds**: headless runner, no renderer/audio modules, `Unlimited` or `Target` pacing.
- **Editor** (pragma.component-editor): runs the runtime in edit mode (simulation phases off,
  `PostUpdate`/`Extract`/`Render` on) and reads and writes scenes through the registry.
- **`f64` transforms** and per-region origins for very large worlds.
- **Hot-reloadable game code** stays out (needs dynamic libraries, DECISIONS #9).
