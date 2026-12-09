//! The foundation of the pragma runtime.
//!
//! **Status: M0, repository foundation.** This crate holds the runtime's error type; the design
//! of everything below is in `docs/architecture.md` and lands milestone by milestone
//! (`docs/roadmap.md`).
//!
//! What this crate will own (roadmap M1, M2, M5):
//!
//! - **The module contract**: the `Module` trait and the context types (`BuildCx`, `StartCx`,
//!   `StopCx`) the app fills, so a module depends on this crate alone
//!   (`docs/architecture.md` §2–§3, DECISIONS.md #9).
//! - **Time**: the `Clock` trait with a system and a manual clock, `FrameTime` (real, virtual,
//!   fixed), so that systems read time from a resource and never from the OS
//!   (`docs/architecture.md` §6, DECISIONS.md #13).
//! - **Frame input**: `FrameInput`, everything that enters a frame from outside (time, platform
//!   and input events, async results) as plain data, the unit of record and replay (§13).
//! - **Reports and faults**: `RuntimeReport`, `Fault`, `Health`, `Degradation` and warning codes
//!   with stable numbers, shared by the app, the supervisor and the integration modules
//!   (`docs/fault-tolerance.md`).
//! - **Settings**: the typed settings model (§12) that modules declare and the app layers.
//!
//! The crate re-exports the [`pragma_core`] and [`pragma_ecs`] it is built with.
#![forbid(unsafe_code)]

mod error;

pub use error::RuntimeError;

/// The `pragma_core` this crate is built with. Naming it through this re-export keeps the
/// version equal to the one the runtime uses (DECISIONS.md #2).
///
/// ```
/// use pragma_runtime_core::pragma_core::prelude::{PoolConfig, ThreadPool};
///
/// // The runtime creates the engine's one pool; every component runs its work on it.
/// let pool = ThreadPool::new(PoolConfig::default())?;
/// let (a, b) = pool.join(|| 1, || 2)?;
/// assert_eq!(a + b, 3);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub use pragma_core;

/// The `pragma_ecs` this crate is built with: the world that holds the engine's state
/// (DECISIONS.md #7).
///
/// ```
/// use pragma_runtime_core::pragma_ecs::World;
///
/// let mut world = World::new();
/// let entity = world.spawn()?;
/// assert!(world.contains(entity));
/// # Ok::<(), pragma_runtime_core::pragma_ecs::EcsError>(())
/// ```
pub use pragma_ecs;
