//! [`ReflectError`].

use pragma_runtime_core::pragma_ecs::{EcsError, Entity};

/// What went wrong in reflection: registering a type, walking a field path, converting a
/// [`Value`](crate::Value), or reaching a component of an entity.
///
/// Every operation that fails leaves the value, the registry and the world as they were.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[non_exhaustive]
pub enum ReflectError {
    /// A stable type name is empty, or contains whitespace or one of `[`, `]`.
    #[error("invalid type name {name:?}: it must be non-empty, without whitespace or brackets")]
    InvalidTypeName {
        /// The rejected name.
        name: String,
    },
    /// Two different Rust types were registered under one stable name.
    #[error("the type name {name:?} is already registered for another type ({existing})")]
    DuplicateName {
        /// The stable name.
        name: &'static str,
        /// The Rust type that holds it (`core::any::type_name`).
        existing: &'static str,
    },
    /// No type is registered under this stable name.
    #[error("no type is registered under the name {name:?}")]
    UnknownType {
        /// The name looked up.
        name: String,
    },
    /// The type is registered, but not as a component.
    #[error("{name} is registered, but not as a component")]
    NotAComponent {
        /// The stable name.
        name: &'static str,
    },
    /// The entity is not alive.
    #[error("the entity {entity} is not alive")]
    NoSuchEntity {
        /// The entity.
        entity: Entity,
    },
    /// The entity is alive but has no such component.
    #[error("the entity {entity} has no {component}")]
    MissingComponent {
        /// The entity.
        entity: Entity,
        /// The component's stable name.
        component: &'static str,
    },
    /// A field path does not parse (`translation.x`, `items[2].hp`, `0` are valid).
    #[error("invalid field path {path:?}: {reason}")]
    InvalidPath {
        /// The path.
        path: String,
        /// What is wrong with it.
        reason: &'static str,
    },
    /// A segment of a field path names no field of the value it is applied to: an unknown
    /// field, a field of another enum variant, an index past the end, `0` of a `None`.
    #[error("no field {segment:?} at {path:?}")]
    NoSuchField {
        /// The path up to and including the segment.
        path: String,
        /// The segment.
        segment: String,
    },
    /// A write reached a read-only field or a read-only type (inspector metadata, or a type
    /// such as `Parent` that only its own commands may change).
    #[error("{path:?} is read-only")]
    ReadOnly {
        /// The path (empty for the whole value).
        path: String,
    },
    /// A numeric write is outside the field's declared range.
    #[error("{value} is outside the range {min}..={max} of {path:?}")]
    OutOfRange {
        /// The path.
        path: String,
        /// The rejected value.
        value: f64,
        /// The minimum.
        min: f64,
        /// The maximum.
        max: f64,
    },
    /// A [`Value`](crate::Value) of the wrong shape for the type (or an integer that does not
    /// fit it).
    #[error("expected {expected}, found {found}")]
    TypeMismatch {
        /// What the type accepts.
        expected: &'static str,
        /// What the value is.
        found: &'static str,
    },
    /// A struct or enum value misses a field the type needs to be built from it.
    #[error("missing field {field:?} of {ty}")]
    MissingField {
        /// The type's stable name.
        ty: &'static str,
        /// The field.
        field: &'static str,
    },
    /// An enum value names a variant the type does not have.
    #[error("{ty} has no variant {variant:?}")]
    UnknownVariant {
        /// The type's stable name.
        ty: &'static str,
        /// The variant.
        variant: String,
    },
    /// A stored value is of a newer version than the registered type.
    #[error("{name} version {found} is newer than the registered version {current}")]
    NewerVersion {
        /// The type's stable name.
        name: String,
        /// The version found.
        found: u32,
        /// The registered version.
        current: u32,
    },
    /// No migration from `from` to `from + 1` is registered for the type.
    #[error("{name} has no migration from version {from}")]
    MissingMigration {
        /// The type's stable name.
        name: String,
        /// The version without a step.
        from: u32,
    },
    /// A migration step is registered twice, or for a version the type does not have.
    #[error("invalid migration of {name} from version {from}: {reason}")]
    InvalidMigration {
        /// The type's stable name.
        name: String,
        /// The `from` version.
        from: u32,
        /// What is wrong.
        reason: &'static str,
    },
    /// The ECS refused to insert a component.
    #[error(transparent)]
    Ecs(#[from] EcsError),
}

/// A reflection error inside a module callback (registering types in `build`) becomes
/// [`RuntimeError::Custom`](pragma_runtime_core::RuntimeError::Custom) with its message, so
/// `?` works there.
impl From<ReflectError> for pragma_runtime_core::RuntimeError {
    fn from(error: ReflectError) -> Self {
        Self::custom(error)
    }
}
