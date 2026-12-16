//! Errors, warnings and limits of scenes.

use pragma_runtime_core::pragma_ecs::{EcsError, Entity};
use pragma_runtime_reflect::ReflectError;
use pragma_runtime_transform::HierarchyError;

/// What went wrong in the text of a scene, and where.
///
/// ```
/// use pragma_runtime_scene::SceneData;
///
/// let error = SceneData::from_text("pragma-scene 1\nentity 0 {\n  oops\n}\n").unwrap_err();
/// assert_eq!((error.line(), error.column()), (3, 3));
/// ```
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[error("line {line}, column {column}: {kind}")]
pub struct ParseError {
    line: usize,
    column: usize,
    kind: ParseErrorKind,
}

impl ParseError {
    pub(crate) const fn new(line: usize, column: usize, kind: ParseErrorKind) -> Self {
        Self { line, column, kind }
    }

    /// The line, from 1.
    #[must_use]
    pub const fn line(&self) -> usize {
        self.line
    }

    /// The column in characters, from 1.
    #[must_use]
    pub const fn column(&self) -> usize {
        self.column
    }

    /// What is wrong.
    #[must_use]
    pub const fn kind(&self) -> &ParseErrorKind {
        &self.kind
    }
}

/// The kinds of [`ParseError`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ParseErrorKind {
    /// The text does not start with `pragma-scene <version>`.
    #[error("not a pragma scene: the text must start with `pragma-scene <version>`")]
    BadHeader,
    /// The format version is not the one this crate reads.
    #[error("unsupported scene format version {found} (this runtime reads version {supported})")]
    UnsupportedVersion {
        /// The version in the text.
        found: u64,
        /// The version this crate reads.
        supported: u32,
    },
    /// A different token was expected.
    #[error("expected {what}, found {found}")]
    Expected {
        /// What the grammar needs here.
        what: &'static str,
        /// What the text has.
        found: String,
    },
    /// A number that does not parse or does not fit.
    #[error("invalid number {text:?}")]
    InvalidNumber {
        /// The token.
        text: String,
    },
    /// A string without its closing quote.
    #[error("unterminated string")]
    UnterminatedString,
    /// An unknown or malformed escape in a string.
    #[error("invalid escape in a string")]
    InvalidEscape,
    /// An enum variant without a name.
    #[error("an enum variant needs a name")]
    BadVariant,
    /// An `override` line before any `prefab` line of the entity.
    #[error("`override` needs a `prefab` line first")]
    OverrideWithoutPrefab,
    /// The same entity id twice.
    #[error("entity {id} is defined twice")]
    DuplicateEntity {
        /// The id.
        id: u64,
    },
    /// The id of "no entity" used as an entity or child id.
    #[error("the id 18446744073709551615 is reserved")]
    ReservedId,
    /// Values nested deeper than [`ParseLimits::max_depth`].
    #[error("values nested deeper than {max} levels")]
    TooDeep {
        /// The limit.
        max: usize,
    },
    /// More entities than [`ParseLimits::max_entities`].
    #[error("more than {max} entities")]
    TooManyEntities {
        /// The limit.
        max: usize,
    },
}

/// Limits for parsing untrusted text.
///
/// ```
/// use pragma_runtime_scene::ParseLimits;
/// assert_eq!(ParseLimits::default().max_depth, 64);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct ParseLimits {
    /// The deepest nesting of values.
    pub max_depth: usize,
    /// The most entities in a scene.
    pub max_entities: usize,
}

impl Default for ParseLimits {
    fn default() -> Self {
        Self {
            max_depth: 64,
            max_entities: 1_000_000,
        }
    }
}

impl ParseLimits {
    /// A different nesting limit.
    #[must_use]
    pub const fn with_max_depth(mut self, max: usize) -> Self {
        self.max_depth = max;
        self
    }

    /// A different entity count limit.
    #[must_use]
    pub const fn with_max_entities(mut self, max: usize) -> Self {
        self.max_entities = max;
        self
    }
}

/// What can go wrong saving, loading or snapshotting.
///
/// A failed load leaves the world as it was; a failed snapshot restore may have applied part
/// of the snapshot (see [`Snapshot::restore`](crate::Snapshot::restore)).
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[non_exhaustive]
pub enum SceneError {
    /// No more scene ids are available.
    #[error("scene id space exhausted")]
    IdExhausted,
    /// The text is not a valid scene.
    #[error(transparent)]
    Parse(#[from] ParseError),
    /// The binary data is not a valid scene.
    #[error(transparent)]
    Decode(#[from] crate::DecodeError),
    /// The same entity id twice in a scene.
    #[error("entity {id} is defined twice")]
    DuplicateEntity {
        /// The id.
        id: u64,
    },
    /// The reserved id of "no entity" used for an entity.
    #[error("the entity id {id} is reserved")]
    ReservedId {
        /// The id.
        id: u64,
    },
    /// An entity lists a child the scene does not define.
    #[error("entity {parent} lists the unknown child {child}")]
    UnknownChild {
        /// The parent.
        parent: u64,
        /// The missing child.
        child: u64,
    },
    /// An entity is listed as a child of two entities.
    #[error("entity {child} is the child of two entities")]
    MultipleParents {
        /// The child.
        child: u64,
    },
    /// A component's value does not fit its type.
    #[error("entity {entity}, component {component}: {source}")]
    Component {
        /// The scene id of the entity.
        entity: u64,
        /// The component's stable name.
        component: String,
        /// The reflection error.
        source: ReflectError,
    },
    /// A hierarchy command was refused (a cycle, or deeper than the limit).
    #[error("entity {parent} cannot take {child} as a child: {source}")]
    Hierarchy {
        /// The scene id of the parent.
        parent: u64,
        /// The scene id of the child.
        child: u64,
        /// The reason.
        source: HierarchyError,
    },
    /// The loader has [`LoaderConfig::max_in_flight`](crate::LoaderConfig::max_in_flight)
    /// requests running already.
    #[error("{max} scene loads are already in flight")]
    LoaderBusy {
        /// The limit.
        max: usize,
    },
    /// A scene source larger than the loader's limit.
    #[error("a scene source of {bytes} bytes is over the limit of {max}")]
    SourceTooLarge {
        /// The size.
        bytes: usize,
        /// The limit.
        max: usize,
    },
    /// The task that parses a scene failed (it panicked or the executor stopped).
    #[error("the scene loading task failed: {0}")]
    LoaderFailed(String),
    /// A recovery file name that is not a plain file stem (letters, digits, `_`, `-`).
    #[error("invalid recovery file name {name:?}")]
    InvalidRecoveryName {
        /// The name.
        name: String,
    },
    /// The world has more entities than a recovery file may hold.
    #[error("{entities} entities are over the recovery file limit of {max}")]
    RecoveryTooLarge {
        /// The entities.
        entities: usize,
        /// The limit.
        max: usize,
    },
    /// An entity is a prefab instance but no [`PrefabLibrary`](crate::PrefabLibrary) was given.
    #[error(
        "entity {entity} is an instance of the prefab {prefab:?}; instantiate with a prefab library"
    )]
    UnresolvedPrefab {
        /// The scene id of the instance.
        entity: u64,
        /// The prefab's name.
        prefab: String,
    },
    /// The library has no prefab of that name.
    #[error("entity {entity}: no prefab named {prefab:?}")]
    UnknownPrefab {
        /// The scene id of the instance.
        entity: u64,
        /// The prefab's name.
        prefab: String,
    },
    /// A prefab contains itself, directly or through other prefabs.
    #[error("the prefab {prefab:?} contains itself")]
    PrefabCycle {
        /// The prefab's name.
        prefab: String,
    },
    /// Expanding the prefab went deeper or larger than the library's limits.
    #[error("expanding the prefab {prefab:?} exceeds the library's limits")]
    PrefabTooLarge {
        /// The prefab's name.
        prefab: String,
    },
    /// A prefab scene must have exactly one root entity.
    #[error("the prefab {prefab:?} has {roots} roots, it needs exactly one")]
    PrefabRoots {
        /// The prefab's name.
        prefab: String,
        /// The roots it has.
        roots: usize,
    },
    /// An override names an entity, a component or a path the prefab does not have.
    #[error("prefab {prefab:?}, entity {entity}, {component}: {source}")]
    PrefabOverride {
        /// The prefab's name.
        prefab: String,
        /// The entity inside the prefab.
        entity: u64,
        /// The component.
        component: String,
        /// What is wrong with the path.
        source: Box<ReflectError>,
    },
    /// An entity to save or snapshot is not alive.
    #[error("the entity {entity} is not alive")]
    NoSuchEntity {
        /// The entity.
        entity: Entity,
    },
    /// Reflection failed.
    #[error(transparent)]
    Reflect(#[from] ReflectError),
    /// The hierarchy refused a restore step.
    #[error(transparent)]
    HierarchyRestore(#[from] HierarchyError),
    /// The world refused a change (out of memory, ids exhausted).
    #[error(transparent)]
    Ecs(#[from] EcsError),
    /// A file could not be read or written.
    #[error("{path}: {message}")]
    Io {
        /// The path.
        path: String,
        /// The operating system's message.
        message: String,
    },
}

/// Something skipped or repaired while saving or loading; the scene is still usable.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum SceneWarning {
    /// The scene has a component whose type is not registered; it is kept as an
    /// [`OpaqueComponents`](crate::OpaqueComponents) entry and written again when the entity is
    /// saved.
    UnknownComponent {
        /// The scene id of the entity.
        entity: u64,
        /// The stable name in the file.
        component: String,
    },
    /// The scene has a read-only component (derived state such as `pragma.GlobalTransform`);
    /// it was skipped.
    ReadOnlyComponent {
        /// The scene id of the entity.
        entity: u64,
        /// The stable name in the file.
        component: String,
    },
    /// A component holds a reference to an entity that is not in the scene (saved as `@none`,
    /// or `@id` of an entity the file does not define); loaded as a dangling reference.
    DanglingReference {
        /// The scene id of the entity that holds the reference.
        entity: u64,
        /// The component's stable name.
        component: String,
    },
}

impl std::fmt::Display for SceneWarning {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnknownComponent { entity, component } => {
                write!(
                    f,
                    "entity {entity}: component {component} is not registered, skipped"
                )
            }
            Self::ReadOnlyComponent { entity, component } => {
                write!(
                    f,
                    "entity {entity}: component {component} is read-only, skipped"
                )
            }
            Self::DanglingReference { entity, component } => write!(
                f,
                "entity {entity}: {component} refers to an entity outside the scene"
            ),
        }
    }
}
