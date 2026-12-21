# pragma.component-runtime

[![CI](https://github.com/razedproduction/pragma.component-runtime/actions/workflows/ci.yml/badge.svg)](https://github.com/razedproduction/pragma.component-runtime/actions/workflows/ci.yml)
![MSRV](https://img.shields.io/badge/MSRV-1.88-orange)
![License](https://img.shields.io/badge/license-MIT-blue)

**pragma.component-runtime** is a pure-Rust, fast and fault-tolerant game runtime for the
**pragma** ecosystem, built on [pragma.core](https://github.com/razedproduction/pragma.core) and
[pragma_ecs](https://github.com/razedproduction/pragma.component-ecs).

It is the layer that turns pragma components into an engine. Every component leaves the same
things to "the engine": the game loop, time, transforms, App and plugins, and what to do when
something fails. The runtime owns them once, for every game:

- **Modules.** An engine is a set of modules over one `pragma_ecs::World`; the module graph
  (dependencies, cycles, duplicates) is validated before anything starts. The built-in
  integrations of the platform, input, assets, renderer, physics, audio and UI are modules with
  exactly the access a game's own module has.
- **The frame.** A fixed list of phases, each a validated parallel `pragma_ecs` schedule on the
  one pragma.core pool; events that live exactly one frame across phases and fixed steps; a
  fixed step with an explicit overrun policy and interpolation; time only from resources, never
  from a clock; simulation of frame N+1 overlapping rendering of N.
- **The supervisor.** Faults are contained to a system, a module or the app; optional modules
  are quarantined, essential ones recovered with backoff; budgets drive degradation; a hang
  monitor names a stuck phase; every crash leaves a report, and repeated crashes start in safe
  mode.
- **Transforms, states, scenes.** A hierarchy that cannot be corrupted, propagated in parallel
  and skipping what did not change; typed app states; versioned scenes and prefabs with
  migrations, safe on untrusted files; snapshots and exact replays.

## Status

**0.4.0 — E4 and M4 (scenes in text and binary, migrations, prefabs, async loading, snapshots, checkpoints, record and replay) on top of E1 and E3 of the editor slice.** On top of M1 (the loop: `App` and modules with a validated
module graph, the fixed phases on `pragma_ecs` schedules with exclusive steps and a sequential
render stage, events updated once per frame, time and clocks, the fixed step, the headless runner,
the `RuntimeReport` skeleton): the transform hierarchy — `Transform`, `GlobalTransform`,
`Parent`, `Children`, hierarchy commands that cannot build a cycle, parallel propagation from
what changed, `TransformModule` on `pragma_math`; the runner hook pragma.engine's platform runner
uses — the runner's events in `FrameInput`, suspend/resume, single steps while paused, the data
directory; every module callback's panic caught; a first `TestApp`; reflection (E3) —
`#[derive(Reflect)]`, a `TypeRegistry` with stable names, field enumeration with inspector
metadata, typed and dynamic field access by path, and the components of an entity read and
written by name, one mechanism for the inspector, undo, the UI property grid and scenes. Every frame is deterministic
on any worker count and a warm frame allocates nothing. Next: E4 for the editor (scenes) and fault tolerance (M2). See the [roadmap](docs/roadmap.md).

## The pragma ecosystem

```
game                        gameplay modules and systems, content
pragma.engine               integration modules: platform, input, assets, renderer, physics, audio, ui (DECISIONS #36)
pragma_runtime              App, modules, frame loop, fixed step, transforms, scenes, supervisor  <- this repository
pragma_ecs (1.x)            World, queries, systems, schedules, commands, events
pragma_core (1.x)           thread pool, frame graph, async tasks
```

The runtime is the one place that creates the pragma.core pool and executor; components run on
them and never depend on the runtime.

## A sketch (M1–M7; `TransformModule` is M3, the other modules are pragma.engine's)

```rust
use pragma_runtime::prelude::*;

struct Combat;
impl Module for Combat {
    fn name(&self) -> &'static str { "game.combat" }
    fn dependencies(&self) -> &[Dependency] {
        const DEPENDENCIES: &[Dependency] = &[Dependency::required("pragma.physics")];
        DEPENDENCIES
    }
    fn criticality(&self) -> Criticality { Criticality::Essential }
    fn build(&mut self, cx: &mut BuildCx<'_>) -> Result<(), RuntimeError> {
        cx.add_system(Phase::FixedUpdate, "damage", damage)?;   // a pragma_ecs system
        cx.add_system(Phase::Update, "hud", hud)?;
        Ok(())
    }
}

let mut app = App::builder(AppConfig::default())?        // the pool, the executor, the World
    .module(TransformModule::default())?
    .module(PhysicsModule::default())?                    // pragma_engine_physics (pragma.engine)
    .module(RenderModule::default())?                     // pragma_engine_renderer (pragma.engine)
    .module(Combat)?
    .build()?;                                            // graph and schedules validated here
app.run(PlatformRunner::new(window_config))?;             // the engine's runner; HeadlessRunner for tests and servers
```

## Design

- [Architecture](docs/architecture.md): modules, the frame and its phases, time, fixed step,
  pipelined frames, transforms, states, scenes, settings, determinism, the supervisor
- [Fault tolerance](docs/fault-tolerance.md): the guarantees RT1–RT10, the fault model, the
  mechanisms and how every fault is tested
- [Integration](docs/integration.md): what the integration modules (in pragma.engine) need from pragma_ecs,
  pragma.core and the components, and the fallbacks
- [Performance](docs/performance.md): targets and methodology
- [Roadmap](docs/roadmap.md)
- [Decision log](DECISIONS.md)

## Security

See [SECURITY.md](SECURITY.md).

## Reliability

The same rules as pragma.core, checked in CI on every PR:

- **Pure Rust.** No C/C++ compiled into the dependency tree (`cargo deny`, `tools/audit_workspace.py`).
- **No panics in the library.** `unwrap`/`expect`/`panic!`/unchecked indexing are denied by lints;
  failures are typed `#[non_exhaustive]` errors or reported faults.
- **No `unsafe`** in any crate (`#![forbid(unsafe_code)]`, [DECISIONS #6](DECISIONS.md)). The only
  `unsafe` is a counting test allocator, budgeted in `layers.toml` (#42).
- **Layered.** Crates depend only on lower layers (`layers.toml`).
- **Deterministic.** The same world hashes per frame on any worker count, both frame modes and
  both platforms (from M1, against golden files).

## Building

```bash
cargo test --workspace --all-features
cargo run --release -p runtime_sim -- --verify 1,2,4   # the determinism suite
```

The toolchain is pinned in `rust-toolchain.toml` (1.99.0); the minimum supported Rust version is
1.88, the same as pragma.core. See [CONTRIBUTING.md](CONTRIBUTING.md) for the full check list.

## Platforms

Windows and Linux (x86_64), tested in CI.

## License

[MIT](LICENSE) © 2026 razed
