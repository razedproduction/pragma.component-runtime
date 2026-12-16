//! Prefabs: scenes that other scenes instantiate, with overrides and nesting (DECISIONS #52).

use std::collections::{BTreeMap, BTreeSet};

use pragma_runtime_core::pragma_ecs::Entity;
use pragma_runtime_core::pragma_ecs::World;
use pragma_runtime_reflect::TypeRegistry;

use crate::world::{LoadMode, Loaded, instantiate, map_entities};
use crate::{SceneComponent, SceneData, SceneEntity, SceneError};

/// The prefabs a scene can instantiate, by name.
///
/// A prefab is a [`SceneData`] with exactly one root entity (an entity that is nobody's child).
/// An entity of a scene that has a `prefab` line is replaced, when the scene is instantiated,
/// by a copy of the prefab: the prefab's root takes the instance's id and its own components
/// are replaced or extended by the instance's, the rest of the prefab gets fresh ids, and the
/// instance's overrides are applied. Prefabs may contain instances of other prefabs; a cycle,
/// a depth beyond [`max_depth`](Self::with_max_depth) or more than
/// [`max_entities`](Self::with_max_entities) expanded entities is an error.
///
/// Overrides address the prefab's own entities by their ids in the prefab and apply to the
/// stored value of the component (resave a prefab whose component has an older version before
/// overriding inside it). The prefab link is not kept in the world: saving an instantiated
/// scene writes the expanded entities.
///
/// ```
/// use pragma_runtime_scene::{Override, PrefabInstance, PrefabLibrary, SceneData, SceneEntity};
/// use pragma_runtime_scene::reflect::Value;
///
/// let mut enemy = SceneData::new();
/// enemy.entities.push(
///     SceneEntity::new(0)
///         .with_component("game.Hp", Value::Struct(vec![("hp".into(), Value::F32(10.0))]))
///         .with_child(1),
/// );
/// enemy.entities.push(SceneEntity::new(1).with_component("pragma.Name", Value::from("gun")));
/// let mut library = PrefabLibrary::new();
/// library.insert("enemy", enemy)?;
///
/// let mut level = SceneData::new();
/// level.entities.push(SceneEntity::new(5).with_prefab(
///     PrefabInstance::new("enemy").with_override(Override::new(0, "game.Hp", "hp", Value::F32(99.0))),
/// ));
/// let flat = library.expand(&level)?;
/// assert_eq!(flat.entities.len(), 2);
/// assert_eq!(flat.entities[0].id, 5);
/// assert_eq!(flat.entities[0].components[0].value.field("hp"), Some(&Value::F32(99.0)));
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug, Clone)]
pub struct PrefabLibrary {
    prefabs: BTreeMap<String, SceneData>,
    max_depth: usize,
    max_entities: usize,
}

impl Default for PrefabLibrary {
    fn default() -> Self {
        Self {
            prefabs: BTreeMap::new(),
            max_depth: 16,
            max_entities: 1_000_000,
        }
    }
}

impl PrefabLibrary {
    /// An empty library with the default limits (nesting 16, 1 000 000 entities).
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// A different nesting limit.
    #[must_use]
    pub const fn with_max_depth(mut self, max: usize) -> Self {
        self.max_depth = max;
        self
    }

    /// A different limit of expanded entities.
    #[must_use]
    pub const fn with_max_entities(mut self, max: usize) -> Self {
        self.max_entities = max;
        self
    }

    /// Adds (or replaces) the prefab `name`.
    ///
    /// # Errors
    ///
    /// The errors of [`SceneData::validate`]; [`SceneError::PrefabRoots`] unless the prefab has
    /// exactly one root.
    pub fn insert(&mut self, name: impl Into<String>, scene: SceneData) -> Result<(), SceneError> {
        let name = name.into();
        scene.validate()?;
        let roots = roots(&scene);
        if roots.len() != 1 {
            return Err(SceneError::PrefabRoots {
                prefab: name,
                roots: roots.len(),
            });
        }
        self.prefabs.insert(name, scene);
        Ok(())
    }

    /// The prefab `name`.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&SceneData> {
        self.prefabs.get(name)
    }

    /// The scene with every prefab instance replaced by its expansion (the entities of a scene
    /// without instances are returned as they are).
    ///
    /// # Errors
    ///
    /// [`SceneError::UnknownPrefab`], [`SceneError::PrefabCycle`], [`SceneError::PrefabTooLarge`],
    /// [`SceneError::PrefabOverride`], and the errors of [`SceneData::validate`].
    pub fn expand(&self, scene: &SceneData) -> Result<SceneData, SceneError> {
        scene.validate()?;
        let mut count = 0_usize;
        self.flatten(scene, &mut Vec::new(), &mut count)
    }

    fn flatten(
        &self,
        scene: &SceneData,
        stack: &mut Vec<String>,
        count: &mut usize,
    ) -> Result<SceneData, SceneError> {
        let mut next = scene
            .entities
            .iter()
            .map(|e| e.id)
            .max()
            .map_or(0, |m| m.saturating_add(1));
        next = next.max(scene.next_id);
        let mut out = SceneData::new();
        out.next_id = scene.next_id;
        for entity in &scene.entities {
            let Some(instance) = &entity.prefab else {
                bump(count, self.max_entities, &instance_name(stack))?;
                out.entities.push(entity.clone());
                continue;
            };
            if stack.len() >= self.max_depth {
                return Err(SceneError::PrefabTooLarge {
                    prefab: instance.source.clone(),
                });
            }
            if stack.contains(&instance.source) {
                return Err(SceneError::PrefabCycle {
                    prefab: instance.source.clone(),
                });
            }
            let source =
                self.prefabs
                    .get(&instance.source)
                    .ok_or_else(|| SceneError::UnknownPrefab {
                        entity: entity.id,
                        prefab: instance.source.clone(),
                    })?;
            stack.push(instance.source.clone());
            let mut inner = self.flatten(source, stack, count)?;
            stack.pop();

            // Overrides, on the prefab's own ids.
            for over in &instance.overrides {
                let fail = |reason| SceneError::PrefabOverride {
                    prefab: instance.source.clone(),
                    entity: over.entity,
                    component: over.component.clone(),
                    source: Box::new(reason),
                };
                let target = inner
                    .entities
                    .iter_mut()
                    .find(|e| e.id == over.entity)
                    .ok_or_else(|| {
                        fail(pragma_runtime_reflect::ReflectError::NoSuchField {
                            path: format!("entity {}", over.entity),
                            segment: over.entity.to_string(),
                        })
                    })?;
                match target
                    .components
                    .iter_mut()
                    .find(|c| c.name == over.component)
                {
                    Some(component) if over.path.is_empty() => {
                        component.value = over.value.clone();
                        component.version = None;
                    }
                    Some(component) => {
                        *component.value.path_mut(&over.path).map_err(fail)? = over.value.clone();
                    }
                    None if over.path.is_empty() => target.components.push(SceneComponent::new(
                        over.component.clone(),
                        over.value.clone(),
                    )),
                    None => {
                        return Err(fail(pragma_runtime_reflect::ReflectError::NoSuchField {
                            path: over.component.clone(),
                            segment: over.component.clone(),
                        }));
                    }
                }
            }

            // Ids: the root becomes the instance, the rest get fresh ids.
            let root = roots(&inner).first().copied().unwrap_or(0);
            let mut map: BTreeMap<u64, u64> = BTreeMap::new();
            for e in &inner.entities {
                if e.id == root {
                    map.insert(e.id, entity.id);
                } else {
                    map.insert(e.id, next);
                    next = next.checked_add(1).ok_or(SceneError::IdExhausted)?;
                }
            }
            for mut e in inner.entities {
                e.id = map.get(&e.id).copied().unwrap_or(e.id);
                for child in &mut e.children {
                    *child = map.get(child).copied().unwrap_or(*child);
                }
                for c in &mut e.components {
                    map_entities(&mut c.value, &mut |t| {
                        Entity::from_bits(map.get(&t.to_bits()).copied().unwrap_or(t.to_bits()))
                    });
                }
                if e.id == entity.id {
                    // The instance's own components replace or extend the prefab root's.
                    for own in &entity.components {
                        match e.components.iter_mut().find(|c| c.name == own.name) {
                            Some(slot) => *slot = own.clone(),
                            None => e.components.push(own.clone()),
                        }
                    }
                    e.children.extend(entity.children.iter().copied());
                }
                bump(count, self.max_entities, &instance.source)?;
                out.entities.push(e);
            }
        }
        Ok(out)
    }
}

fn instance_name(stack: &[String]) -> String {
    stack.last().cloned().unwrap_or_default()
}

fn bump(count: &mut usize, max: usize, prefab: &str) -> Result<(), SceneError> {
    *count = count.saturating_add(1);
    if *count > max {
        return Err(SceneError::PrefabTooLarge {
            prefab: prefab.to_owned(),
        });
    }
    Ok(())
}

/// The entities that are nobody's child, in scene order.
fn roots(scene: &SceneData) -> Vec<u64> {
    let children: BTreeSet<u64> = scene
        .entities
        .iter()
        .flat_map(|e| e.children.iter().copied())
        .collect();
    scene
        .entities
        .iter()
        .map(|e| e.id)
        .filter(|id| !children.contains(id))
        .collect()
}

impl SceneEntity {
    /// Whether the entity is the root of a prefab instance.
    #[must_use]
    pub const fn is_prefab_instance(&self) -> bool {
        self.prefab.is_some()
    }
}

/// Expands the prefab instances of `scene` with `library` and [`instantiate`]s the result.
///
/// # Errors
///
/// The errors of [`PrefabLibrary::expand`] and [`instantiate`].
pub fn instantiate_with_prefabs(
    world: &mut World,
    types: &TypeRegistry,
    library: &PrefabLibrary,
    scene: &SceneData,
    mode: LoadMode,
) -> Result<Loaded, SceneError> {
    let flat = library.expand(scene)?;
    instantiate(world, types, &flat, mode)
}
