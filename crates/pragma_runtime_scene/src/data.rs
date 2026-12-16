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
}

/// One entity of a scene.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct SceneEntity {
    /// The id, stable inside the scene and across saves of the same entities.
    pub id: u64,
    /// The components: stable type name and value, in file order.
    pub components: Vec<(String, Value)>,
    /// The ids of the children, in sibling order. The parent is implied.
    pub children: Vec<u64>,
}

impl SceneEntity {
    /// An entity with `id`, no components and no children.
    #[must_use]
    pub const fn new(id: u64) -> Self {
        Self {
            id,
            components: Vec::new(),
            children: Vec::new(),
        }
    }

    /// Adds a component.
    #[must_use]
    pub fn with_component(mut self, name: impl Into<String>, value: Value) -> Self {
        self.components.push((name.into(), value));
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
