//! The pragma runtime transform hierarchy (`docs/architecture.md` §8, DECISIONS #21, #47).
//!
//! **Status: E1 and E3 of the editor slice** — the hierarchy part of M3; the floating origin and
//! interpolation come later (roadmap).
//!
//! - **Components**: [`Transform`] (local translation, rotation, scale), [`GlobalTransform`]
//!   (the derived world transform, an `Affine3`), [`Parent`] and [`Children`]. Math types are
//!   [`pragma_math`]'s.
//! - **The hierarchy changes only through hierarchy commands** — [`set_parent`],
//!   [`remove_parent`], [`despawn_recursive`] on a `&mut World`, or [`HierarchyCommand`]
//!   events sent by systems. `Parent` and `Children` have no public constructors, and
//!   `set_parent` rejects cycles and depths over [`TransformConfig::max_depth`] with a typed
//!   [`HierarchyError`], so a hierarchy cannot be corrupted.
//! - **Propagation** ([`Propagation`]) recomputes only the subtrees of what changed, in
//!   parallel, iteratively, and writes back in a fixed order: the same `GlobalTransform`s on
//!   any number of workers.
//! - [`TransformModule`] puts both in the frame: the hierarchy step at the end of every phase,
//!   propagation at the end of `PostUpdate`; it registers the components in the world's
//!   [`TypeRegistry`](reflect::TypeRegistry) ([`register_types`], E3).
//!
//! ```
//! use pragma_runtime_transform::core::pragma_core::prelude::{PoolConfig, ThreadPool};
//! use pragma_runtime_transform::core::pragma_ecs::World;
//! use pragma_runtime_transform::core::ExclusiveStep;
//! use pragma_runtime_transform::math::{Quat, Vec3};
//! use pragma_runtime_transform::{GlobalTransform, Propagation, Transform, TransformConfig, set_parent};
//!
//! let mut world = World::new();
//! let ship = world.spawn_bundle((Transform::from_xyz(0.0, 0.0, -10.0),))?;
//! let turret = world.spawn_bundle((Transform::from_xyz(0.0, 2.0, 0.0)
//!     .with_rotation(Quat::from_rotation_y(std::f32::consts::FRAC_PI_2)),))?;
//! let barrel = world.spawn_bundle((Transform::from_xyz(0.0, 0.0, -1.0),))?;
//! set_parent(&mut world, turret, ship)?;
//! set_parent(&mut world, barrel, turret)?;
//!
//! let pool = ThreadPool::new(PoolConfig::default().with_workers(1))?;
//! Propagation::new(TransformConfig::default()).run(&mut world, &pool)?;
//! let tip = world.get::<GlobalTransform>(barrel).ok_or("not propagated")?.translation();
//! assert!(tip.abs_diff_eq(Vec3::new(-1.0, 2.0, -10.0), 1e-6));
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
#![forbid(unsafe_code)]

mod components;
mod hierarchy;
mod module;
mod propagate;

pub use components::{Children, GlobalTransform, Parent, Transform};
pub use hierarchy::{
    HierarchyCommand, HierarchyError, HierarchyEvent, HierarchyStep, TransformConfig, depth,
    despawn_recursive, remove_parent, set_parent,
};
pub use module::{TransformModule, register_types};
pub use propagate::{Propagation, TransformReport};

/// Reflection (`pragma_runtime_reflect`): the components are `Reflect` and registered by
/// [`TransformModule`] (DECISIONS #50).
pub use pragma_runtime_reflect as reflect;

/// The runtime core: errors, time, frame input, reports, settings (`pragma_runtime_core`).
pub use pragma_runtime_core as core;

/// The ecosystem's math (`pragma_math`), whose types the components use (DECISIONS #22, #47).
///
/// ```
/// use pragma_runtime_transform::math::{Affine3, Vec3};
/// assert_eq!(Affine3::IDENTITY.transform_point3(Vec3::X), Vec3::X);
/// ```
pub use pragma_math as math;
