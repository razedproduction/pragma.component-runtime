//! The pragma runtime application.
//!
//! **Status: M0, repository foundation.** Planned (roadmap M1, M2, M3, M5): `App`, the single
//! owner of the engine — the pool, the executor, the `World` and the modules; the module graph,
//! validated once at build time (dependencies, cycles, duplicate names); the frame loop with its
//! fixed phases (`docs/architecture.md` §5), each a `pragma_ecs` schedule, exclusive steps
//! between them and the render stage after `Extract`; the fixed-step
//! accumulator with interpolation (§7); app states (§9); runners (headless now, the platform's
//! event loop through an integration module); and the supervisor that contains, recovers and
//! reports faults (`docs/fault-tolerance.md`).
//!
//! The app is built on the runtime core, re-exported under a short name:
//!
//! ```
//! use pragma_runtime_app::core::RuntimeError;
//! use pragma_runtime_app::core::pragma_ecs::World;
//! # let _ = (std::marker::PhantomData::<RuntimeError>, World::new());
//! ```
#![forbid(unsafe_code)]

/// The runtime core: errors, time, frame input, reports, settings (`pragma_runtime_core`).
pub use pragma_runtime_core as core;
