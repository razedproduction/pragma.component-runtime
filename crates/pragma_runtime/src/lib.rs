//! A fast, fault-tolerant game runtime built on
//! [`pragma_core`](https://docs.rs/pragma_core) and [`pragma_ecs`](https://docs.rs/pragma_ecs).
//!
//! **Status: M0, repository foundation.** This facade re-exports the runtime's crates behind
//! features; `docs/architecture.md` in the repository describes the design and
//! `docs/roadmap.md` the order it lands in.
//!
//! | Feature | Default | Crate | Module |
//! |---|---|---|---|
//! | — | always | `pragma_runtime_core`: errors, time, frame input, reports, settings | [`core`] |
//! | — | always | `pragma_runtime_app`: `App`, modules, the frame loop, the supervisor | [`app`] |
//! | `transform` | ✅ | `pragma_runtime_transform`: the transform hierarchy | `transform` |
//! | `scene` | ✅ | `pragma_runtime_scene`: scenes, prefabs, snapshots (implies `transform`) | `scene` |
//!
//! The runtime is the layer that turns pragma components into an engine. The modules that
//! integrate the platform, input, assets, the renderer, physics, audio and the UI live in
//! pragma.engine (`pragma_engine_<component>`, DECISIONS #36).
//!
//! ```
//! use pragma_runtime::RuntimeError;
//! use pragma_runtime::pragma_core::base::BaseError;
//!
//! let error = RuntimeError::from(BaseError::CapacityExhausted);
//! assert!(!error.is_out_of_memory());
//! ```
#![forbid(unsafe_code)]

pub use pragma_runtime_app::core::{RuntimeError, pragma_core, pragma_ecs};
pub use pragma_runtime_app::{self as app, core};

/// The transform hierarchy (`pragma_runtime_transform`).
#[cfg(feature = "transform")]
pub use pragma_runtime_transform as transform;

/// Scenes, prefabs, the type registry and snapshots (`pragma_runtime_scene`).
#[cfg(feature = "scene")]
pub use pragma_runtime_scene as scene;
