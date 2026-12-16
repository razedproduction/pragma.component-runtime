//! The scene as plain data: [`SceneData`] and [`SceneEntity`].

use std::collections::{BTreeMap, BTreeSet};

use pragma_runtime_core::pragma_ecs::Entity;
use pragma_runtime_reflect::Value;

use crate::SceneError;

/// The version of the text format this crate writes and reads (`pragma-scene 1`).
pub const FORMAT_VERSION: u32 = 1;

/// The scene-local id that stands for "no entity" inside a value: written `@none`, loaded as
/// [`DANGLING`]. It is never a valid entity id of a scene.
pub const NO_ENTITY_ID: u64 = u64::MAX;

/// What an entity reference to nothing is loaded as: an id no world ever hands out
/// (`Entity::from_bits(u64::MAX)`), so `world.contains(DANGLING)` is always false.
pub const DANGLING: Entity = Entity::from_bits(NO_ENTITY_ID);

/// A scene: entities with stable ids, as data. Entity references inside component values are
/// scene-local ids carried as `Value::Entity(Entity::from_bits(id))` (`DANGLING` for none).
///
/// ```
/// use pragma_runtime_scene::{SceneData, SceneEntity};
/// use pragma_runtime_scene::reflect::Value;
///
/// let mut scene = SceneData::new();
/// scene.entities.push(SceneEntity::new(0).with_component("pragma.Name", Value::from("Root")));
/// let text = scene.to_text();
/// assert_eq!(SceneData::from_text(&text)?, scene);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug, Clone, Default, PartialEq)]
#[non_exhaustive]
pub struct SceneData {
    /// The entities, in file order (a scene captured from a world is sorted by id).
    pub entities: Vec<SceneEntity>,
    /// Lower bound for future ids when replacing a world. Zero derives it from live ids.
    pub next_id: u64,
}

/// One component of a scene entity: the type's stable name, the version of the type that wrote
/// the value (`None`: the current one), and the value.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct SceneComponent {
    /// The stable type name.
    pub name: String,
    /// The type's version when the value was saved; older ones go through the registered
    /// migrations when the scene is loaded.
    pub version: Option<u32>,
    /// The value.
    pub value: Value,
}

impl SceneComponent {
    /// A component of the current version.
    #[must_use]
    pub fn new(name: impl Into<String>, value: Value) -> Self {
        Self {
            name: name.into(),
            version: None,
            value,
        }
    }

    /// The same component saved at `version`.
    #[must_use]
    pub const fn at_version(mut self, version: u32) -> Self {
        self.version = Some(version);
        self
    }
}

/// An entity that stands for an instance of a prefab: the prefab's entities are spawned under
/// it, with the overrides applied (see [`PrefabLibrary`](crate::PrefabLibrary)).
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct PrefabInstance {
    /// The prefab's name in the library.
    pub source: String,
    /// What this instance changes.
    pub overrides: Vec<Override>,
}

impl PrefabInstance {
    /// An instance of `source` without overrides.
    #[must_use]
    pub fn new(source: impl Into<String>) -> Self {
        Self {
            source: source.into(),
            overrides: Vec::new(),
        }
    }

    /// Adds an override.
    #[must_use]
    pub fn with_override(mut self, over: Override) -> Self {
        self.overrides.push(over);
        self
    }
}

/// A change an instance makes to the prefab: the value at `path` of `component` on the prefab's
/// entity `entity` (the empty path replaces, or adds, the whole component).
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Override {
    /// The id of the entity inside the prefab's scene.
    pub entity: u64,
    /// The component's stable name.
    pub component: String,
    /// A field path (`translation.x`, `items[2].hp`) or empty.
    pub path: String,
    /// The new value.
    pub value: Value,
}

impl Override {
    /// An override.
    #[must_use]
    pub fn new(
        entity: u64,
        component: impl Into<String>,
        path: impl Into<String>,
        value: Value,
    ) -> Self {
        Self {
            entity,
            component: component.into(),
            path: path.into(),
            value,
        }
    }
}

/// One entity of a scene.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct SceneEntity {
    /// The id, stable inside the scene and across saves of the same entities.
    pub id: u64,
    /// The components in file order.
    pub components: Vec<SceneComponent>,
    /// The ids of the children, in sibling order. The parent is implied.
    pub children: Vec<u64>,
    /// Set if the entity is the root of a prefab instance.
    pub prefab: Option<PrefabInstance>,
}

impl SceneEntity {
    /// An entity with `id`, no components and no children.
    #[must_use]
    pub const fn new(id: u64) -> Self {
        Self {
            id,
            components: Vec::new(),
            children: Vec::new(),
            prefab: None,
        }
    }

    /// Adds a component of the current version.
    #[must_use]
    pub fn with_component(mut self, name: impl Into<String>, value: Value) -> Self {
        self.components.push(SceneComponent::new(name, value));
        self
    }

    /// Adds a component as saved at `version`.
    #[must_use]
    pub fn with_versioned(mut self, name: impl Into<String>, version: u32, value: Value) -> Self {
        self.components
            .push(SceneComponent::new(name, value).at_version(version));
        self
    }

    /// Makes the entity the root of an instance of a prefab.
    #[must_use]
    pub fn with_prefab(mut self, instance: PrefabInstance) -> Self {
        self.prefab = Some(instance);
        self
    }

    /// Adds a child id.
    #[must_use]
    pub fn with_child(mut self, id: u64) -> Self {
        self.children.push(id);
        self
    }
}

impl SceneData {
    /// An empty scene.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            entities: Vec::new(),
            next_id: 0,
        }
    }

    /// Checks the scene's structure: unique ids, no reserved id, every child exists and has
    /// one parent. (Cycles and depth are checked by the hierarchy commands when the scene is
    /// instantiated.)
    ///
    /// # Errors
    ///
    /// [`SceneError::DuplicateEntity`], [`SceneError::ReservedId`],
    /// [`SceneError::UnknownChild`], [`SceneError::MultipleParents`].
    pub fn validate(&self) -> Result<(), SceneError> {
        let mut ids = BTreeSet::new();
        for entity in &self.entities {
            if entity.id == NO_ENTITY_ID {
                return Err(SceneError::ReservedId { id: entity.id });
            }
            if !ids.insert(entity.id) {
                return Err(SceneError::DuplicateEntity { id: entity.id });
            }
        }
        let mut parents: BTreeMap<u64, u64> = BTreeMap::new();
        for entity in &self.entities {
            for &child in &entity.children {
                if !ids.contains(&child) {
                    return Err(SceneError::UnknownChild {
                        parent: entity.id,
                        child,
                    });
                }
                if parents.insert(child, entity.id).is_some() {
                    return Err(SceneError::MultipleParents { child });
                }
            }
        }
        Ok(())
    }
}
