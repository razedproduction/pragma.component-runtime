//! The pragma runtime transform hierarchy.
//!
//! **Status: M0, repository foundation.** Planned (roadmap M3): `Transform` (local translation,
//! rotation, scale) and `GlobalTransform` components, the `Parent` / `Children` hierarchy changed
//! only through commands that reject cycles and bound the depth, propagation as an exclusive
//! step that recomputes only the subtrees of changed entities, in parallel, and a floating origin for large worlds
//! (`docs/architecture.md` §8). Physics writes poses back into this hierarchy; the renderer, audio
//! and UI bridges read `GlobalTransform` from it.
//!
//! ```
//! use pragma_runtime_transform::core::RuntimeError;
//! # let _ = std::marker::PhantomData::<RuntimeError>;
//! ```
#![forbid(unsafe_code)]

/// The runtime core: errors, time, frame input, reports, settings (`pragma_runtime_core`).
pub use pragma_runtime_core as core;
