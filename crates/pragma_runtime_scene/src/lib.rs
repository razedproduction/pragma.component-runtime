//! The pragma runtime scenes (roadmap M4, stage E4).
//!
//! - **Scene data** ([`SceneData`], [`SceneEntity`]): entities with stable ids inside the scene,
//!   components by the stable names of the type registry, values as reflected [`Value`](reflect::Value)s,
//!   the hierarchy as ordered child lists.
//! - **Text encoding** (DECISIONS #51): [`SceneData::to_text`] and [`SceneData::from_text`]; a
//!   readable, deterministic format with a version header, errors with line and column.
//! - **Worlds**: [`capture`] / [`save_to_string`] / [`save_to_file`] a world or a selection;
//!   [`instantiate`] / [`load_from_str`] / [`load_from_file`] into a world (add or replace),
//!   with entity references remapped, the hierarchy rebuilt through the hierarchy commands and
//!   unregistered components skipped with a [`SceneWarning`].
//! - **Snapshots** ([`Snapshot`]): the registered state of a world, taken before play mode and
//!   restored when it stops.
//!
//! - **Versions and migrations**, **opaque** unregistered components, **prefabs** with overrides
//!   and nesting ([`PrefabLibrary`]), a **binary encoding** with decoder limits
//!   ([`SceneData::to_binary`], [`DecodeLimits`]), **asynchronous loading** ([`SceneLoader`],
//!   [`SceneQueue`], [`SceneStep`]), **checkpoints** ([`Checkpoints`]) and **record and replay**
//!   of `FrameInput` ([`Recorder`], [`Replayer`]).
//!
//! ```
//! use pragma_runtime_scene::{Capture, LoadMode, load_from_str, save_to_string};
//! use pragma_runtime_scene::app::core::{Name, pragma_ecs::World};
//! use pragma_runtime_scene::reflect::TypeRegistry;
//! use pragma_runtime_scene::transform;
//!
//! let mut world = World::new();
//! TypeRegistry::update(&mut world, |t| { transform::register_types(t)?; pragma_runtime_scene::register_types(t) })?;
//! let types = TypeRegistry::from_world(&world);
//! world.spawn_bundle((Name::new("Hero"),))?;
//!
//! let (text, _) = save_to_string(&world, &types, Capture::World)?;
//! let mut other = World::new();
//! load_from_str(&mut other, &types, &text, LoadMode::Add)?;
//! assert_eq!(save_to_string(&other, &types, Capture::World)?.0, text);
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
#![forbid(unsafe_code)]

mod binary;
mod checkpoint;
mod data;
mod error;
mod loader;
mod module;
mod prefab;
mod replay;
mod snapshot;
mod text;
mod world;

pub use binary::{BINARY_VERSION, DecodeError, DecodeErrorKind, DecodeLimits};
pub use checkpoint::{Checkpoint, CheckpointConfig, Checkpoints};
pub use data::{
    DANGLING, FORMAT_VERSION, NO_ENTITY_ID, Override, PrefabInstance, SceneComponent, SceneData,
    SceneEntity,
};
pub use error::{ParseError, ParseErrorKind, ParseLimits, SceneError, SceneWarning};
pub use loader::{LoaderConfig, ParsedScene, SceneLoader, SceneQueue, SceneSource, SceneStep};
pub use module::{OpaqueComponents, SCENE_ID_NAME, SceneId, SceneModule, register_types};
pub use prefab::{PrefabLibrary, instantiate_with_prefabs};
pub use replay::{FrameRecord, Recorder, Recording, ReplayError, Replayer};
pub use snapshot::{RestoreReport, Snapshot};
pub use world::{
    Capture, Captured, LoadMode, Loaded, all_entities, assign_scene_ids, capture,
    despawn_scene_entity, instantiate, load_from_binary, load_from_file, load_from_str,
    load_from_str_with, map_entities, resolve_scene_id, save_to_file, save_to_string,
    spawn_scene_entity, with_descendants,
};

/// The application: `App`, modules, the frame loop (`pragma_runtime_app`).
pub use pragma_runtime_app as app;
/// Reflection and the type registry (`pragma_runtime_reflect`).
pub use pragma_runtime_reflect as reflect;
/// The transform hierarchy (`pragma_runtime_transform`).
pub use pragma_runtime_transform as transform;
