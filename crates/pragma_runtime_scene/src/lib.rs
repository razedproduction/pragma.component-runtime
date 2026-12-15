//! The pragma runtime scenes.
//!
//! **Status: M0, repository foundation.** The type registry lives in `pragma_runtime_reflect` (E3,
//! DECISIONS #50). Planned (roadmap M4, E4): migrations between type versions, scenes as versioned data in a text and a binary
//! encoding, prefabs with overrides and nesting, instantiation into a `World` as an exclusive
//! step with entity remapping, limits for untrusted input, and world snapshots for checkpoints and
//! replays (`docs/architecture.md` §10, §13).
//!
//! ```
//! use pragma_runtime_scene::{app, transform};
//! # let _ = (std::marker::PhantomData::<app::core::RuntimeError>, std::marker::PhantomData::<transform::core::RuntimeError>);
//! ```
#![forbid(unsafe_code)]

/// The application: `App`, modules, the frame loop (`pragma_runtime_app`).
pub use pragma_runtime_app as app;
/// The transform hierarchy (`pragma_runtime_transform`).
pub use pragma_runtime_transform as transform;
