//! A fast, fault-tolerant game runtime built on
//! [`pragma_core`](https://docs.rs/pragma_core) and [`pragma_ecs`](https://docs.rs/pragma_ecs).
//!
//! **Status: 0.3.0 (M1, the loop, and E1 and E3 of the editor slice).** This facade re-exports the runtime's crates behind features, with a
//! [`prelude`]; `docs/architecture.md` in the repository describes the design and
//! `docs/roadmap.md` the order it lands in.
//!
//! | Feature | Default | Crate | Module |
//! |---|---|---|---|
//! | — | always | `pragma_runtime_core`: errors, time, frame input, reports, settings | [`core`] |
//! | — | always | `pragma_runtime_app`: `App`, modules, the frame loop, the supervisor | [`app`] |
//! | — | always | `pragma_runtime_reflect`: `Reflect` and its derive, `TypeRegistry`, field paths | [`reflect`] |
//! | `transform` | ✅ | `pragma_runtime_transform`: the transform hierarchy, `pragma_math` | `transform` |
//! | `scene` | ✅ | `pragma_runtime_scene`: scenes, prefabs, snapshots (implies `transform`) | `scene` |
//!
//! The runtime is the layer that turns pragma components into an engine. The modules that
//! integrate the platform, input, assets, the renderer, physics, audio and the UI live in
//! pragma.engine (`pragma_engine_<component>`, DECISIONS #36).
//!
//! ```
//! use std::time::Duration;
//! use pragma_runtime::prelude::*;
//!
//! struct Position(f32);
//! struct Velocity(f32);
//!
//! struct Movement;
//!
//! impl Module for Movement {
//!     fn name(&self) -> &'static str {
//!         "game.movement"
//!     }
//!     fn build(&mut self, cx: &mut BuildCx<'_>) -> Result<(), RuntimeError> {
//!         cx.add_system(
//!             Phase::FixedUpdate,
//!             "integrate",
//!             |mut bodies: View<(&mut Position, &Velocity)>, fixed: Res<FixedTime>| -> Result<(), EcsError> {
//!                 for (mut position, velocity) in bodies.iter_mut()? {
//!                     position.0 += velocity.0 * fixed.dt_secs();
//!                 }
//!                 Ok(())
//!             },
//!         )?;
//!         Ok(())
//!     }
//!     fn start(&mut self, cx: &mut StartCx<'_>) -> Result<(), RuntimeError> {
//!         cx.world().spawn_bundle((Position(0.0), Velocity(1.0)))?;
//!         Ok(())
//!     }
//! }
//!
//! let time = TimeConfig::default().with_fixed_dt(Duration::from_millis(10));
//! let mut app = App::builder(AppConfig::default().with_workers(1).with_time(time))?
//!     .module(Movement)?
//!     .build()?;
//! // One simulated second as fast as possible: 100 frames of 10 ms.
//! app.run(HeadlessRunner::frames(100).with_fixed_delta(Duration::from_millis(10)))?;
//! assert_eq!(app.report().map(|r| r.totals.fixed_steps), Some(100));
//! # Ok::<(), RuntimeError>(())
//! ```
#![forbid(unsafe_code)]

pub use pragma_runtime_app::core::{RuntimeError, pragma_core, pragma_ecs};
pub use pragma_runtime_app::{self as app, core};

/// Reflection: `Reflect` and `#[derive(Reflect)]`, `Value`, field paths, inspector metadata,
/// the `TypeRegistry` with component access by name (`pragma_runtime_reflect`, DECISIONS #50).
///
/// Through the facade the derive needs to be told where the crate is:
///
/// ```
/// use pragma_runtime::prelude::*;
///
/// #[derive(Reflect)]
/// #[reflect(crate = "pragma_runtime::reflect", name = "game.Speed")]
/// struct Speed(#[reflect(min = 0, max = 10)] f32);
///
/// let mut speed = Speed(1.0);
/// assert_eq!(speed.set_path("0", &Value::F32(4.0))?, Value::F32(1.0));
/// # Ok::<(), pragma_runtime::reflect::ReflectError>(())
/// ```
pub use pragma_runtime_reflect as reflect;

/// The items most games and modules use, in one import.
///
/// ```
/// use pragma_runtime::prelude::*;
///
/// let app = App::builder(AppConfig::default().with_workers(1))?.build()?;
/// assert_eq!(app.lifecycle(), Lifecycle::Built);
/// # Ok::<(), RuntimeError>(())
/// ```
pub mod prelude {
    pub use pragma_runtime_app::core::pragma_core::prelude::ThreadPool;
    pub use pragma_runtime_app::core::pragma_ecs::{
        Commands, EcsError, Entity, EventReader, EventWriter, Query, Res, ResMut, View, World,
    };
    pub use pragma_runtime_app::core::{
        AppExit, AsyncResult, AsyncResults, BuildCx, Clock, ControlEvent, Criticality, DataDir,
        Dependency, ExternalEvents, FixedTime, FrameInput, FrameTime, Lifecycle, ManualClock,
        Module, Name, OverrunPolicy, Phase, RenderInput, RenderOutcome, RequestId, RuntimeError,
        RuntimeReport, StartCx, StopCx, SystemClock, TimeConfig, TimeControl,
    };
    pub use pragma_runtime_app::{
        App, AppBuilder, AppConfig, HeadlessRunner, RunSummary, Runner, SuspendPolicy,
    };
    pub use pragma_runtime_reflect::{Reflect, ReflectPath, TypeRegistry, Value};

    #[cfg(feature = "transform")]
    pub use pragma_runtime_transform::math::{Affine3, Quat, Vec3};
    #[cfg(feature = "transform")]
    pub use pragma_runtime_transform::{
        Children, GlobalTransform, HierarchyCommand, HierarchyError, HierarchyEvent, Parent,
        Transform, TransformConfig, TransformModule, despawn_recursive, remove_parent, set_parent,
    };
}

/// The transform hierarchy (`pragma_runtime_transform`).
#[cfg(feature = "transform")]
pub use pragma_runtime_transform as transform;

/// Scenes, prefabs, the type registry and snapshots (`pragma_runtime_scene`).
#[cfg(feature = "scene")]
pub use pragma_runtime_scene as scene;
