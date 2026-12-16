//! Reflection for the pragma runtime: one mechanism for the editor's inspector, the UI property
//! grid, undo and scenes (DECISIONS #50).
//!
//! **Status: 0.3.0 (E3 of the editor slice).**
//!
//! - [`Reflect`], implemented with `#[derive(Reflect)]`: the type's [`TypeInfo`] (a stable
//!   name, a version, its fields or variants with inspector metadata [`FieldMeta`]), conversion
//!   to and from [`Value`] (plain data: primitives, structs, enums, lists, options), and
//!   navigation by field name and list index.
//! - [`ReflectPath`]: typed (`path::<f32>("translation.x")`) and dynamic
//!   (`get_path`, `set_path`) access by a [`FieldPath`]; `set_path` enforces read-only flags
//!   and ranges and returns the old value (the undo record).
//! - [`TypeRegistry`]: the registered types by stable name and `TypeId`, and the components of
//!   an entity by name: list them, read and write a field, insert from a `Value`, remove.
//!
//! # The derive
//!
//! ```
//! use pragma_runtime_reflect::{Reflect, ReflectPath, TypeRegistry, Value};
//! use pragma_math::Vec3;
//!
//! /// A light source.
//! #[derive(Reflect)]
//! #[reflect(name = "game.Light", version = 1)]
//! struct Light {
//!     /// Linear RGB.
//!     #[reflect(color)]
//!     color: Vec3,
//!     #[reflect(min = 0.0, max = 1000.0, step = 0.5, unit = "lm")]
//!     intensity: f32,
//!     kind: LightKind,
//!     #[reflect(hidden)]
//!     cache_slot: u32,
//!     #[reflect(skip)]
//!     scratch: Vec<u8>, // not reflected: takes `Default` when built from a value
//! }
//!
//! #[derive(Reflect)]
//! #[reflect(name = "game.LightKind")]
//! enum LightKind {
//!     Point,
//!     Spot { angle: f32 },
//!     Area(f32, f32),
//! }
//!
//! let mut light = Light {
//!     color: Vec3::ONE,
//!     intensity: 10.0,
//!     kind: LightKind::Point,
//!     cache_slot: 0,
//!     scratch: Vec::new(),
//! };
//! let info = Light::type_info();
//! assert_eq!(info.doc(), Some("A light source."));
//! assert!(info.field("color").is_some_and(|f| f.meta().is_color()));
//! assert!(info.field("scratch").is_none());
//!
//! light.set_path("kind", &Value::Enum {
//!     variant: "Spot".into(),
//!     fields: vec![("angle".into(), Value::F32(0.5))],
//! })?;
//! assert_eq!(*light.path::<f32>("kind.angle")?, 0.5);
//! light.set_path("color.y", &Value::F32(0.25))?;
//! assert_eq!(light.color.y, 0.25);
//! # Ok::<(), pragma_runtime_reflect::ReflectError>(())
//! ```
//!
//! Type attributes: `name = "..."` (the stable name; default the type's identifier — give an
//! explicit, namespaced one to every type that is stored in scenes), `version = N` (default 1),
//! `read_only`, `crate = "path"` (where the generated code finds this crate, default
//! `::pragma_runtime_reflect`; `pragma_runtime::reflect` through the facade). Field
//! attributes: `skip` (the field must implement `Default`), `min = …, max = …` (both),
//! `step = …`, `hidden`, `read_only`, `color`, `unit = "..."`, `label = "..."`,
//! `tooltip = "..."` (default: the first line of the field's doc comment). Generic type
//! parameters get a `Reflect` bound; all instances share the stable name.
//!
//! # Components through the registry
//!
//! A type registered with [`TypeRegistry::register_component`] is reached on entities by its
//! stable name, through monomorphized `pragma_ecs` calls (`World::get`, `get_mut`, `insert`,
//! `remove`): no dynamic component API and no `unsafe` are needed. Components of unregistered
//! types are invisible to it.
#![forbid(unsafe_code)]

mod error;
mod impls;
mod info;
mod reflect;
mod registry;
mod value;

pub use error::ReflectError;
pub use info::{FieldInfo, FieldMeta, PrimitiveKind, TypeInfo, TypeKind, VariantInfo};
pub use reflect::{FieldPath, Reflect, ReflectPath, Segment};
pub use registry::{MigrationFn, TypeRegistration, TypeRegistry};
pub use value::Value;

/// `#[derive(Reflect)]` (see the crate documentation for its attributes).
pub use pragma_runtime_reflect_derive::Reflect;

/// The helpers the derive macro's generated code calls. Not part of the API.
#[doc(hidden)]
pub mod __private {
    pub use crate::value::{
        expect_enum, expect_struct, require_field, unknown_field, unknown_variant,
    };
    pub use core::any::Any;
    pub use core::default::Default;
    pub use core::option::Option::{self, None, Some};
    pub use core::result::Result::{self, Err, Ok};
    pub use std::borrow::ToOwned;
    pub use std::string::String;
    pub use std::vec::Vec;
}
