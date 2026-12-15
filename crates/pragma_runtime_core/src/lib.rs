//! The foundation of the pragma runtime.
//!
//! **Status: 0.3.0 (M1, the loop, and E1 and E3 of the editor slice).** This crate holds what modules and the app share, so that a module
//! depends on this crate alone (`docs/architecture.md` §2, DECISIONS #9):
//!
//! - **The module contract**: the [`Module`] trait, [`Dependency`], [`Criticality`], and the
//!   concrete context types [`BuildCx`], [`StartCx`], [`StopCx`] that the app fills. Registering
//!   a system is generic over `pragma_ecs::IntoSystem`, which a trait object cannot offer, so
//!   the contexts are structs. Panics in callbacks are caught by [`call_module`].
//! - **Phases**: the fixed list [`Phase`] (DECISIONS #11), [`PerPhase`]; exclusive steps
//!   ([`ExclusiveStep`], DECISIONS #33) and the render stage ([`RenderTask`], [`RenderInput`]).
//! - **The registry** the contexts fill and the app consumes ([`Registry`], [`Registered`],
//!   [`SystemTable`]).
//! - **Time** (DECISIONS #12, #13): [`Clock`], [`SystemClock`], [`ManualClock`]; the resources
//!   [`FrameTime`], [`FixedTime`] and [`TimeControl`]; [`TimeConfig`] with the
//!   [`OverrunPolicy`].
//! - **Frame input** (DECISIONS #28): [`FrameInput`] with [`ControlEvent`]s and
//!   [`AsyncResult`]s by [`RequestId`]; the [`AsyncResults`] resource; the [`AppExit`] event.
//! - **Reports** (DECISIONS #30): [`RuntimeReport`] with [`FaultRecord`]s and a
//!   [`ModuleReport`] per module.
//! - **Entities**: [`Name`], a human-readable name the editor shows (E3).
//! - **Errors**: [`RuntimeError`].
//!
//! ```
//! use pragma_runtime_core::pragma_ecs::{EcsError, ResMut};
//! use pragma_runtime_core::{BuildCx, Module, Phase, RuntimeError};
//!
//! struct Frames(u64);
//!
//! /// Counts frames: a module with one resource and one system.
//! struct FrameCounter;
//!
//! impl Module for FrameCounter {
//!     fn name(&self) -> &'static str {
//!         "game.frames"
//!     }
//!     fn build(&mut self, cx: &mut BuildCx<'_>) -> Result<(), RuntimeError> {
//!         cx.world().insert_resource(Frames(0));
//!         cx.add_system(Phase::Last, "count", |mut frames: ResMut<Frames>| -> Result<(), EcsError> {
//!             frames.0 += 1;
//!             Ok(())
//!         })?;
//!         Ok(())
//!     }
//! }
//! # let _ = FrameCounter;
//! ```
//!
//! The crate re-exports the [`pragma_core`] and [`pragma_ecs`] it is built with.
#![forbid(unsafe_code)]

mod context;
mod error;
mod input;
mod module;
mod name;
mod phase;
mod registry;
mod report;
mod stage;
mod time;

pub use context::{BuildCx, StartCx, StopCx, SystemOrder, validate_name};
pub use error::{Callback, Lifecycle, RuntimeError};
pub use input::{
    AppExit, AsyncResult, AsyncResults, ControlEvent, DataDir, ExternalEvents, FrameInput,
    RequestId,
};
pub use module::{
    Criticality, Dependency, DependencyKind, Module, ModuleId, ModuleState, call_module,
    panic_message,
};
pub use name::Name;
pub use phase::{PerPhase, Phase};
pub use registry::{Registered, Registry, RenderTaskEntry, StepEntry, SystemTable};
pub use report::{FaultRecord, FaultUnit, ModuleReport, ReportTotals, RuntimeReport};
pub use stage::{ExclusiveStep, RenderInput, RenderOutcome, RenderTask};
pub use time::{
    Clock, FixedTime, FrameTime, ManualClock, OverrunPolicy, SystemClock, TimeConfig, TimeControl,
};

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
