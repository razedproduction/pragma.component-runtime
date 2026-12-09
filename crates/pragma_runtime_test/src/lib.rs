//! The pragma runtime test harness.
//!
//! **Status: M0, repository foundation.** Planned (roadmap M1, M2): a headless `TestApp` that runs
//! whole frames on a manual clock with scripted `FrameInput`, hashes the world after every frame,
//! compares runs on 1, 2 and N workers, injects faults (a panicking or failing system, a module
//! that fails to start, a hung phase, an allocation failure) and asserts what the supervisor did
//! about them (`docs/architecture.md` §16, `docs/fault-tolerance.md` §5).
//!
//! It is a public crate so that games and third-party modules test themselves the way the runtime
//! does (DECISIONS.md #26).
//!
//! ```
//! use pragma_runtime_test::{app, scene, transform};
//! # let _ = (std::marker::PhantomData::<app::core::RuntimeError>, std::marker::PhantomData::<scene::app::core::RuntimeError>, std::marker::PhantomData::<transform::core::RuntimeError>);
//! ```
#![forbid(unsafe_code)]

/// The application (`pragma_runtime_app`).
pub use pragma_runtime_app as app;
/// Scenes (`pragma_runtime_scene`).
pub use pragma_runtime_scene as scene;
/// The transform hierarchy (`pragma_runtime_transform`).
pub use pragma_runtime_transform as transform;
