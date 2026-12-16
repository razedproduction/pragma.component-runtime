//! Scenes and worlds: capturing a world as [`SceneData`], instantiating [`SceneData`] into a
//! world, saving and loading text.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use pragma_runtime_core::pragma_ecs::{Entity, Query, World};
use pragma_runtime_reflect::{TypeRegistry, Value};
use pragma_runtime_transform::{Children, HierarchyCommand, remove_parent};

use crate::data::{DANGLING, NO_ENTITY_ID};
use crate::module::OpaqueComponents;
use crate::module::SCENE_ID_NAME;
use crate::{
    ParseLimits, SceneComponent, SceneData, SceneEntity, SceneError, SceneId, SceneWarning,
};

/// Calls `f` on every entity reference inside `value`, replacing it with the result.
///
/// ```
/// use pragma_runtime_scene::map_entities;
/// use pragma_runtime_scene::reflect::Value;
/// use pragma_runtime_scene::app::core::pragma_ecs::Entity;
///
/// let mut v = Value::List(vec![Value::Entity(Entity::from_bits(1)), Value::U64(5)]);
/// map_entities(&mut v, &mut |e| Entity::from_bits(e.to_bits() + 10));
/// assert_eq!(v, Value::List(vec![Value::Entity(Entity::from_bits(11)), Value::U64(5)]));
/// ```
pub fn map_entities(value: &mut Value, f: &mut dyn FnMut(Entity) -> Entity) {
    match value {
        Value::Entity(e) => *e = f(*e),
        Value::Struct(fields) | Value::Enum { fields, .. } => {
            for (_, v) in fields {
                map_entities(v, f);
            }
        }
        Value::List(items) => {
            for v in items {
                map_entities(v, f);
            }
        }
        Value::Option(Some(inner)) => map_entities(inner, f),
        _ => {}
    }
}

/// Every live entity of `world`, in id order.
///
/// # Errors
///
/// The world's error if the query cannot be built.
pub fn all_entities(world: &World) -> Result<Vec<Entity>, SceneError> {
    let mut query = Query::<Entity>::new()?;
    let mut all: Vec<Entity> = query.iter(world)?.collect();
    all.sort_unstable();
    Ok(all)
}

/// `roots` and all their descendants, each once, in id order: the selection for saving a
/// subtree.
///
/// # Errors
///
/// [`SceneError::NoSuchEntity`] if a root is not alive.
pub fn with_descendants(world: &World, roots: &[Entity]) -> Result<Vec<Entity>, SceneError> {
    let mut seen = BTreeSet::new();
    let mut stack: Vec<Entity> = Vec::new();
    for &root in roots {
        if !world.contains(root) {
            return Err(SceneError::NoSuchEntity { entity: root });
        }
        stack.push(root);
    }
    while let Some(entity) = stack.pop() {
        if !seen.insert(entity) {
            continue;
        }
        if let Some(children) = world.get::<Children>(entity) {
            stack.extend(
                children
                    .as_slice()
                    .iter()
                    .copied()
                    .filter(|c| world.contains(*c)),
            );
        }
    }
    Ok(seen.into_iter().collect())
}

/// The ids of `entities`: the entity's own [`SceneId`] unless another entity of the list holds
/// it too, the rest numbered above the largest, in entity order.
fn plan_ids(world: &World, entities: &[Entity]) -> Result<BTreeMap<Entity, u64>, SceneError> {
    let mut ids: BTreeMap<Entity, u64> = BTreeMap::new();
    let mut used: BTreeSet<u64> = BTreeSet::new();
    for &e in entities {
        if let Some(SceneId(id)) = world.get::<SceneId>(e).copied()
            && id != NO_ENTITY_ID
            && used.insert(id)
        {
            ids.insert(e, id);
        }
    }
    let mut next = cursor(world).max(used.last().map_or(0, |m| m.saturating_add(1)));
    for &e in entities {
        if let std::collections::btree_map::Entry::Vacant(slot) = ids.entry(e) {
            slot.insert(allocate(&mut next)?);
        }
    }
    Ok(ids)
}

#[derive(Default)]
struct Index {
    next: u64,
    live: BTreeMap<u64, Entity>,
}

pub(crate) fn cursor(world: &World) -> u64 {
    world.resource::<Index>().map_or(0, |i| i.next)
}

fn allocate(next: &mut u64) -> Result<u64, SceneError> {
    let id = *next;
    *next = id.checked_add(1).ok_or(SceneError::IdExhausted)?;
    Ok(id)
}

/// Resolves an assigned id. Raw ECS despawns invalidate the result immediately.
/// After direct ECS inserts call [`assign_scene_ids`] before lookup.
#[must_use]
pub fn resolve_scene_id(world: &World, id: SceneId) -> Option<Entity> {
    let e = *world.resource::<Index>()?.live.get(&id.0)?;
    (world.get::<SceneId>(e) == Some(&id)).then_some(e)
}

/// Creates an empty scene entity with a fresh stable id.
///
/// ```
/// use pragma_runtime_scene::{spawn_scene_entity, despawn_scene_entity, resolve_scene_id, SceneId};
/// use pragma_runtime_scene::app::core::pragma_ecs::World;
/// let mut world = World::new();
/// let entity = spawn_scene_entity(&mut world)?;
/// assert_eq!(resolve_scene_id(&world, SceneId(0)), Some(entity));
/// despawn_scene_entity(&mut world, entity)?;
/// assert_eq!(resolve_scene_id(&world, SceneId(0)), None);
/// # Ok::<(), pragma_runtime_scene::SceneError>(())
/// ```
///
/// # Errors
/// Returns an error on id exhaustion or an ECS failure.
pub fn spawn_scene_entity(world: &mut World) -> Result<Entity, SceneError> {
    if !world.contains_resource::<Index>() {
        refresh(world, 0)?;
    }
    let mut next = cursor(world);
    let id = allocate(&mut next)?;
    let entity = world.spawn_bundle((SceneId(id),))?;
    if let Some(index) = world.resource_mut::<Index>() {
        index.next = next;
        index.live.insert(id, entity);
    }
    Ok(entity)
}

/// Despawns one entity after the caller has detached its hierarchy links.
/// See [`spawn_scene_entity`] for an example.
///
/// # Errors
/// Returns the ECS error for a stale handle.
pub fn despawn_scene_entity(world: &mut World, entity: Entity) -> Result<(), SceneError> {
    let id = world.get::<SceneId>(entity).copied();
    world.despawn(entity)?;
    if let Some(id) = id
        && let Some(index) = world.resource_mut::<Index>()
        && index.live.get(&id.0) == Some(&entity)
    {
        index.live.remove(&id.0);
    }
    Ok(())
}

pub(crate) fn refresh(world: &mut World, mut next: u64) -> Result<(), SceneError> {
    let mut live = BTreeMap::new();
    for e in all_entities(world)? {
        if let Some(id) = world.get::<SceneId>(e) {
            next = next.max(id.0.saturating_add(1));
            live.insert(id.0, e);
        }
    }
    world.insert_resource(Index { live, next });
    Ok(())
}

/// Gives every entity without a [`SceneId`] (or with one another entity holds too) a fresh
/// one, and returns how many entities were given one. Call it before a snapshot or a save
/// whose ids must stay the same later: ids that are not on the entities are recomputed from
/// the entity order each time.
///
/// ```
/// use pragma_runtime_scene::{SceneId, assign_scene_ids};
/// use pragma_runtime_scene::app::core::pragma_ecs::World;
///
/// let mut world = World::new();
/// let (a, b) = (world.spawn()?, world.spawn()?);
/// assert_eq!(assign_scene_ids(&mut world)?, 2);
/// assert_eq!(world.get::<SceneId>(a), Some(&SceneId(0)));
/// assert_eq!(world.get::<SceneId>(b), Some(&SceneId(1)));
/// assert_eq!(assign_scene_ids(&mut world)?, 0);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
///
/// # Errors
///
/// World errors.
pub fn assign_scene_ids(world: &mut World) -> Result<usize, SceneError> {
    let entities = all_entities(world)?;
    let ids = plan_ids(world, &entities)?;
    let mut changed = 0_usize;
    for (entity, id) in ids {
        if world.get::<SceneId>(entity) != Some(&SceneId(id)) {
            world.insert(entity, SceneId(id))?;
            changed = changed.saturating_add(1);
        }
    }
    refresh(world, cursor(world))?;
    Ok(changed)
}

/// What to capture.
#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub enum Capture<'a> {
    /// Every entity of the world.
    World,
    /// These entities only (see [`with_descendants`]); references to others become `@none`.
    Entities(&'a [Entity]),
}

/// A captured scene and what was skipped or repaired on the way.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Captured {
    /// The scene, sorted by id.
    pub scene: SceneData,
    /// Warnings ([`SceneWarning::DanglingReference`]).
    pub warnings: Vec<SceneWarning>,
}

/// Captures `which` of `world` as a scene: for each entity its id ([`SceneId`] if it has one,
/// else a fresh one above the largest), its registered components except the read-only ones
/// (derived state, `Parent`, `Children`) in registration order, and its children in order.
/// Entity references inside values become scene ids, or `@none` if the target is not captured.
///
/// ```
/// use pragma_runtime_scene::{Capture, SceneModule, capture};
/// use pragma_runtime_scene::app::core::pragma_ecs::World;
/// use pragma_runtime_scene::app::core::Name;
/// use pragma_runtime_scene::reflect::TypeRegistry;
/// use pragma_runtime_scene::transform;
///
/// let mut world = World::new();
/// TypeRegistry::update(&mut world, |t| { transform::register_types(t)?; pragma_runtime_scene::register_types(t) })?;
/// let types = TypeRegistry::from_world(&world);
/// let e = world.spawn_bundle((Name::new("Hero"),))?;
/// let captured = capture(&world, &types, Capture::World)?;
/// assert_eq!(captured.scene.entities.len(), 1);
/// # let _ = (e, SceneModule::NAME);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
///
/// # Errors
///
/// [`SceneError::NoSuchEntity`]; reflection and world errors.
pub fn capture(
    world: &World,
    types: &TypeRegistry,
    which: Capture<'_>,
) -> Result<Captured, SceneError> {
    let entities: Vec<Entity> = match which {
        Capture::World => all_entities(world)?,
        Capture::Entities(list) => {
            let mut set = BTreeSet::new();
            for &e in list {
                if !world.contains(e) {
                    return Err(SceneError::NoSuchEntity { entity: e });
                }
                set.insert(e);
            }
            set.into_iter().collect()
        }
    };

    let ids = plan_ids(world, &entities)?;

    let mut warnings = Vec::new();
    let mut scene = SceneData::new();
    if ids.values().all(|id| id.saturating_add(1) < cursor(world)) {
        scene.next_id = cursor(world);
    }
    for &e in &entities {
        let Some(&id) = ids.get(&e) else { continue };
        let mut out = SceneEntity::new(id);
        for registration in types.components_of(world, e) {
            if registration.info().is_read_only() || registration.name() == SCENE_ID_NAME {
                continue;
            }
            let mut value = types.reflect(world, e, registration.name())?.to_value();
            let mut dangling = false;
            map_entities(&mut value, &mut |target| match ids.get(&target) {
                Some(&t) => Entity::from_bits(t),
                None => {
                    dangling = true;
                    DANGLING
                }
            });
            if dangling {
                warnings.push(SceneWarning::DanglingReference {
                    entity: id,
                    component: registration.name().to_owned(),
                });
            }
            out.components.push(
                SceneComponent::new(registration.name(), value)
                    .at_version(registration.info().version()),
            );
        }
        if let Some(opaque) = world.get::<OpaqueComponents>(e) {
            for component in &opaque.0 {
                let mut component = component.clone();
                let mut dangling = false;
                map_entities(&mut component.value, &mut |target| match ids.get(&target) {
                    Some(&t) => Entity::from_bits(t),
                    None => {
                        dangling = true;
                        DANGLING
                    }
                });
                if dangling {
                    warnings.push(SceneWarning::DanglingReference {
                        entity: id,
                        component: component.name.clone(),
                    });
                }
                out.components.push(component);
            }
        }
        if let Some(children) = world.get::<Children>(e) {
            out.children = children
                .as_slice()
                .iter()
                .filter_map(|c| ids.get(c).copied())
                .collect();
        }
        scene.entities.push(out);
    }
    scene.entities.sort_by_key(|e| e.id);
    Ok(Captured { scene, warnings })
}

/// The text of a captured scene and its warnings.
///
/// # Errors
///
/// As [`capture`].
pub fn save_to_string(
    world: &World,
    types: &TypeRegistry,
    which: Capture<'_>,
) -> Result<(String, Vec<SceneWarning>), SceneError> {
    let captured = capture(world, types, which)?;
    Ok((captured.scene.to_text(), captured.warnings))
}

/// Saves `which` of `world` to the file `path`: written next to it and renamed over it, so a
/// failure never leaves half a scene.
///
/// # Errors
///
/// As [`capture`]; [`SceneError::Io`].
pub fn save_to_file(
    world: &World,
    types: &TypeRegistry,
    which: Capture<'_>,
    path: &Path,
) -> Result<Vec<SceneWarning>, SceneError> {
    let (text, warnings) = save_to_string(world, types, which)?;
    let io = |e: std::io::Error| SceneError::Io {
        path: path.display().to_string(),
        message: e.to_string(),
    };
    let mut temp = path.as_os_str().to_owned();
    temp.push(".tmp");
    let temp = std::path::PathBuf::from(temp);
    std::fs::write(&temp, text).map_err(io)?;
    if let Err(e) = std::fs::rename(&temp, path) {
        let _ = std::fs::remove_file(&temp);
        return Err(io(e));
    }
    Ok(warnings)
}

/// How a scene joins a world.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum LoadMode {
    /// The scene's entities are added to the world's.
    Add,
    /// Require every incoming id to be free, for undo.
    Preserve,
    /// Allocate new ids for every entity, for duplication and templates.
    Fresh,
    /// Every entity the world had is despawned once the scene is in; resources stay.
    Replace,
}

/// The entities a load created.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Loaded {
    /// `(scene id, entity)`, sorted by scene id.
    pub entities: Vec<(u64, Entity)>,
    /// What was skipped or repaired.
    pub warnings: Vec<SceneWarning>,
}

impl Loaded {
    /// The entity the scene id `id` became.
    #[must_use]
    pub fn entity(&self, id: u64) -> Option<Entity> {
        self.entities
            .binary_search_by_key(&id, |(i, _)| *i)
            .ok()
            .and_then(|i| self.entities.get(i))
            .map(|(_, e)| *e)
    }
}

fn rollback(world: &mut World, spawned: &[Entity]) {
    for &e in spawned {
        let _ = remove_parent(world, e);
    }
    for &e in spawned {
        let _ = world.despawn(e);
    }
}

/// Parses `text` and [`instantiate`]s it.
///
/// # Errors
///
/// [`SceneError::Parse`] and the errors of [`instantiate`].
pub fn load_from_str(
    world: &mut World,
    types: &TypeRegistry,
    text: &str,
    mode: LoadMode,
) -> Result<Loaded, SceneError> {
    load_from_str_with(world, types, text, mode, &ParseLimits::default())
}

/// As [`load_from_str`], with explicit limits.
///
/// # Errors
///
/// As [`load_from_str`].
pub fn load_from_str_with(
    world: &mut World,
    types: &TypeRegistry,
    text: &str,
    mode: LoadMode,
    limits: &ParseLimits,
) -> Result<Loaded, SceneError> {
    let scene = SceneData::from_text_with(text, limits)?;
    instantiate(world, types, &scene, mode)
}

/// Decodes binary scene data and [`instantiate`]s it.
///
/// # Errors
///
/// [`SceneError::Decode`] and the errors of [`instantiate`].
pub fn load_from_binary(
    world: &mut World,
    types: &TypeRegistry,
    bytes: &[u8],
    mode: LoadMode,
    limits: &crate::DecodeLimits,
) -> Result<Loaded, SceneError> {
    let scene = SceneData::from_binary_with(bytes, limits).map_err(SceneError::Decode)?;
    instantiate(world, types, &scene, mode)
}

/// Reads the file `path` and loads it.
///
/// # Errors
///
/// [`SceneError::Io`] and the errors of [`load_from_str`].
pub fn load_from_file(
    world: &mut World,
    types: &TypeRegistry,
    path: &Path,
    mode: LoadMode,
) -> Result<Loaded, SceneError> {
    let text = std::fs::read_to_string(path).map_err(|e| SceneError::Io {
        path: path.display().to_string(),
        message: e.to_string(),
    })?;
    load_from_str(world, types, &text, mode)
}

/// Spawns the entities of `scene` into `world`: components by stable name through the
/// registry (unregistered and read-only ones skipped with a warning), entity references
/// remapped to the new entities, then the hierarchy rebuilt with
/// [`HierarchyCommand::SetParent`] in sibling order. Each new entity gets a [`SceneId`] according to [`LoadMode`].
///
/// Atomic: on an error everything spawned is despawned again and the world is as it was
/// (`Replace` despawns the old entities only after the scene is completely in).
///
/// ```
/// use pragma_runtime_scene::{LoadMode, SceneData, instantiate};
/// use pragma_runtime_scene::app::core::pragma_ecs::World;
/// use pragma_runtime_scene::reflect::TypeRegistry;
/// use pragma_runtime_scene::transform::{self, Parent};
///
/// let mut world = World::new();
/// TypeRegistry::update(&mut world, |t| { transform::register_types(t)?; pragma_runtime_scene::register_types(t) })?;
/// let types = TypeRegistry::from_world(&world);
/// let scene = SceneData::from_text("pragma-scene 1\nentity 0 {\n children [1]\n}\nentity 1 {\n}\n")?;
/// let loaded = instantiate(&mut world, &types, &scene, LoadMode::Add)?;
/// let child = loaded.entity(1).ok_or("no child")?;
/// assert_eq!(world.get::<Parent>(child).map(Parent::get), loaded.entity(0));
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
///
/// # Errors
///
/// The errors of [`SceneData::validate`]; [`SceneError::Component`] for a value that does not
/// fit its type; [`SceneError::Hierarchy`] for a cycle or too deep a tree; world errors.
pub fn instantiate(
    world: &mut World,
    types: &TypeRegistry,
    scene: &SceneData,
    mode: LoadMode,
) -> Result<Loaded, SceneError> {
    scene.validate()?;
    if let Some((entity, prefab)) = scene
        .entities
        .iter()
        .find_map(|e| e.prefab.as_ref().map(|p| (e.id, p.source.clone())))
    {
        return Err(SceneError::UnresolvedPrefab { entity, prefab });
    }
    let old: Vec<Entity> = match mode {
        LoadMode::Add | LoadMode::Fresh | LoadMode::Preserve => Vec::new(),
        LoadMode::Replace => all_entities(world)?,
    };
    let mut taken: BTreeSet<u64> = BTreeSet::new();
    if mode != LoadMode::Replace {
        let mut query = Query::<&SceneId>::new()?;
        taken.extend(query.iter(world)?.map(|id| id.get()));
    }

    let mut next = if mode == LoadMode::Replace {
        scene.next_id
    } else {
        cursor(world)
    };
    for id in &taken {
        next = next.max(id.saturating_add(1));
    }
    if mode != LoadMode::Fresh {
        for entity in &scene.entities {
            if mode == LoadMode::Preserve && taken.contains(&entity.id) {
                return Err(SceneError::DuplicateEntity { id: entity.id });
            }
            next = next.max(entity.id.saturating_add(1));
        }
    }
    let mut assigned = BTreeMap::new();
    for entity in &scene.entities {
        let id = if mode == LoadMode::Fresh || taken.contains(&entity.id) {
            allocate(&mut next)?
        } else {
            entity.id
        };
        assigned.insert(entity.id, id);
    }
    let mut spawned: Vec<Entity> = Vec::new();
    let result = build(world, types, scene, &assigned, &mut spawned);
    let loaded = match result {
        Ok(loaded) => loaded,
        Err(error) => {
            rollback(world, &spawned);
            return Err(error);
        }
    };
    for &e in &old {
        let _ = remove_parent(world, e);
    }
    for &e in &old {
        world.despawn(e)?;
    }
    refresh(world, next)?;
    Ok(loaded)
}

fn build(
    world: &mut World,
    types: &TypeRegistry,
    scene: &SceneData,
    assigned: &BTreeMap<u64, u64>,
    spawned: &mut Vec<Entity>,
) -> Result<Loaded, SceneError> {
    let mut map: BTreeMap<u64, Entity> = BTreeMap::new();
    for entity in &scene.entities {
        let e = world.spawn()?;
        spawned.push(e);
        map.insert(entity.id, e);
    }
    let mut warnings = Vec::new();
    for entity in &scene.entities {
        let Some(&e) = map.get(&entity.id) else {
            continue;
        };
        let mut opaque: Vec<SceneComponent> = Vec::new();
        for component in &entity.components {
            let name = &component.name;
            let mut value = component.value.clone();
            let registered = types.get(name).filter(|r| r.is_component());
            if let Some(registration) = registered
                && registration.info().is_read_only()
            {
                warnings.push(SceneWarning::ReadOnlyComponent {
                    entity: entity.id,
                    component: name.clone(),
                });
                continue;
            }
            if registered.is_some()
                && let Some(version) = component.version
            {
                value = types.migrate(name, version, value).map_err(|source| {
                    SceneError::Component {
                        entity: entity.id,
                        component: name.clone(),
                        source,
                    }
                })?;
            }
            let mut dangling = false;
            map_entities(&mut value, &mut |id| match map.get(&id.to_bits()) {
                Some(&target) => target,
                None => {
                    dangling = true;
                    DANGLING
                }
            });
            if dangling {
                warnings.push(SceneWarning::DanglingReference {
                    entity: entity.id,
                    component: name.clone(),
                });
            }
            if registered.is_none() {
                warnings.push(SceneWarning::UnknownComponent {
                    entity: entity.id,
                    component: name.clone(),
                });
                opaque.push(SceneComponent {
                    name: name.clone(),
                    version: component.version,
                    value,
                });
                continue;
            }
            types
                .insert_component(world, e, name, &value)
                .map_err(|source| SceneError::Component {
                    entity: entity.id,
                    component: name.clone(),
                    source,
                })?;
        }
        if !opaque.is_empty() {
            world.insert(e, OpaqueComponents(opaque))?;
        }
        if let Some(&id) = assigned.get(&entity.id) {
            world.insert(e, SceneId(id))?;
        }
    }
    for entity in &scene.entities {
        let Some(&parent) = map.get(&entity.id) else {
            continue;
        };
        for &child_id in &entity.children {
            let Some(&child) = map.get(&child_id) else {
                continue;
            };
            HierarchyCommand::set_parent(child, parent)
                .apply(world)
                .map_err(|source| SceneError::Hierarchy {
                    parent: entity.id,
                    child: child_id,
                    source,
                })?;
        }
    }
    Ok(Loaded {
        entities: map.into_iter().collect(),
        warnings,
    })
}
