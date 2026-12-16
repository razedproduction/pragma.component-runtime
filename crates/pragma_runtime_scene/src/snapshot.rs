//! Snapshots of the registered state of a world, for play mode (DECISIONS #51).

use std::collections::{BTreeMap, BTreeSet};

use pragma_runtime_core::pragma_ecs::{Entity, World};
use pragma_runtime_reflect::{TypeRegistry, Value};
use pragma_runtime_transform::{Children, HierarchyCommand, remove_parent};

use crate::module::{OpaqueComponents, SCENE_ID_NAME};
use crate::world::{all_entities, map_entities};
use crate::{SceneError, SceneId};

#[derive(Debug, Clone, PartialEq)]
struct SnapEntity {
    entity: Entity,
    scene_id: Option<SceneId>,
    opaque: Option<OpaqueComponents>,
    components: Vec<(&'static str, Value)>,
    children: Vec<Entity>,
}

/// The registered state of every entity of a world at one moment: the components of registered,
/// writable types as [`Value`]s, [`SceneId`]s, and the hierarchy. Taken before play mode starts
/// and restored when it stops.
///
/// Not part of a snapshot: resources, components of unregistered types (left as they are on
/// entities that survive), and the read-only derived components (`GlobalTransform`, recomputed
/// by propagation).
///
/// ```
/// use pragma_runtime_scene::Snapshot;
/// use pragma_runtime_scene::app::core::{Name, pragma_ecs::World};
/// use pragma_runtime_scene::reflect::TypeRegistry;
/// use pragma_runtime_scene::transform;
///
/// let mut world = World::new();
/// TypeRegistry::update(&mut world, |t| { transform::register_types(t)?; pragma_runtime_scene::register_types(t) })?;
/// let types = TypeRegistry::from_world(&world);
/// let hero = world.spawn_bundle((Name::new("Hero"),))?;
///
/// let snapshot = Snapshot::capture(&world, &types)?;      // play
/// world.insert(hero, Name::new("Hurt"))?;
/// let extra = world.spawn()?;
/// snapshot.restore(&mut world, &types)?;                  // stop
///
/// assert_eq!(world.get::<Name>(hero).map(|n| n.as_str()), Some("Hero"));
/// assert!(!world.contains(extra));
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug, Clone, PartialEq)]
pub struct Snapshot {
    entities: Vec<SnapEntity>,
    next: u64,
}

/// What [`Snapshot::restore`] did.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct RestoreReport {
    /// Entities that were deleted during play and are back, as `(old, new)`: the ECS cannot
    /// spawn an entity under a given id, so they come back with new ids; every reference in
    /// the restored components and in the hierarchy is remapped. Tools that hold entity ids
    /// (selection, undo) must map them through this list.
    pub respawned: Vec<(Entity, Entity)>,
    /// Entities created during play and removed.
    pub despawned: usize,
    /// Entities of the snapshot now in the world (surviving and respawned).
    pub restored: usize,
}

impl RestoreReport {
    /// The entity `old` is now: itself if it survived, its new id if it was respawned.
    #[must_use]
    pub fn current(&self, old: Entity) -> Entity {
        self.respawned
            .iter()
            .find(|(o, _)| *o == old)
            .map_or(old, |(_, n)| *n)
    }
}

impl Snapshot {
    /// Takes the snapshot of every entity of `world`.
    ///
    /// # Errors
    ///
    /// Reflection and world errors.
    pub fn capture(world: &World, types: &TypeRegistry) -> Result<Self, SceneError> {
        let mut entities = Vec::new();
        for entity in all_entities(world)? {
            let mut components = Vec::new();
            for registration in types.components_of(world, entity) {
                if registration.info().is_read_only() || registration.name() == SCENE_ID_NAME {
                    continue;
                }
                let name = registration.name();
                components.push((name, types.reflect(world, entity, name)?.to_value()));
            }
            entities.push(SnapEntity {
                entity,
                scene_id: world.get::<SceneId>(entity).copied(),
                opaque: world.get::<OpaqueComponents>(entity).cloned(),
                components,
                children: world
                    .get::<Children>(entity)
                    .map(|c| c.as_slice().to_vec())
                    .unwrap_or_default(),
            });
        }
        Ok(Self {
            entities,
            next: crate::world::cursor(world),
        })
    }

    /// The number of entities in the snapshot.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entities.len()
    }

    /// Whether the snapshot has no entities.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entities.is_empty()
    }

    /// The entities of the snapshot, in id order.
    pub fn entities(&self) -> impl Iterator<Item = Entity> + '_ {
        self.entities.iter().map(|e| e.entity)
    }

    /// Puts `world` back to the snapshot: entities created since are despawned; entities that
    /// still exist get exactly the snapshot's registered components (changed ones restored,
    /// added ones removed, removed ones inserted) and hierarchy; entities that were deleted come
    /// back with **new ids** ([`RestoreReport::respawned`]) because the ECS cannot respawn an id,
    /// with their references remapped.
    ///
    /// On an error the restore stops where it is (a registry that no longer matches the
    /// snapshot is the only expected cause); call it again after fixing the cause.
    ///
    /// # Errors
    ///
    /// Reflection, hierarchy and world errors.
    pub fn restore(
        &self,
        world: &mut World,
        types: &TypeRegistry,
    ) -> Result<RestoreReport, SceneError> {
        let wanted: BTreeSet<Entity> = self.entities().collect();
        let present = all_entities(world)?;

        // Flat first: every parent link goes, the snapshot's are rebuilt at the end.
        for &e in &present {
            // An entity without a parent has nothing to detach; any other failure cannot
            // leave the link half-made (the command is atomic).
            let _ = remove_parent(world, e);
        }
        // What is left of `Children` is stale (a plain despawn leaves its entry in a living
        // parent until the hierarchy step prunes it).
        for &e in &present {
            if world.contains(e) && world.get::<Children>(e).is_some() {
                world.remove::<Children>(e)?;
            }
        }
        let mut report = RestoreReport::default();
        for &e in &present {
            if !wanted.contains(&e) {
                world.despawn(e)?;
                report.despawned = report.despawned.saturating_add(1);
            }
        }

        let mut now: BTreeMap<Entity, Entity> = BTreeMap::new();
        for snap in &self.entities {
            if world.contains(snap.entity) {
                now.insert(snap.entity, snap.entity);
            } else {
                let new = world.spawn()?;
                now.insert(snap.entity, new);
                report.respawned.push((snap.entity, new));
            }
        }

        let restorable: Vec<&'static str> = types
            .iter()
            .filter(|r| r.is_component() && !r.info().is_read_only() && r.name() != SCENE_ID_NAME)
            .map(|r| r.name())
            .collect();
        for snap in &self.entities {
            let Some(&target) = now.get(&snap.entity) else {
                continue;
            };
            for &name in &restorable {
                match snap.components.iter().find(|(n, _)| *n == name) {
                    Some((_, value)) => {
                        let mut value = value.clone();
                        map_entities(&mut value, &mut |e| now.get(&e).copied().unwrap_or(e));
                        types.insert_component(world, target, name, &value)?;
                    }
                    None => {
                        types.remove_component(world, target, name)?;
                    }
                }
            }
            match &snap.opaque {
                Some(opaque) => {
                    let mut opaque = opaque.clone();
                    for component in &mut opaque.0 {
                        map_entities(&mut component.value, &mut |e| {
                            now.get(&e).copied().unwrap_or(e)
                        });
                    }
                    world.insert(target, opaque)?;
                }
                None => {
                    world.remove::<OpaqueComponents>(target)?;
                }
            }
            match snap.scene_id {
                Some(id) => {
                    world.insert(target, id)?;
                }
                None => {
                    world.remove::<SceneId>(target)?;
                }
            }
        }

        for snap in &self.entities {
            let Some(&parent) = now.get(&snap.entity) else {
                continue;
            };
            for child in &snap.children {
                let Some(&child) = now.get(child) else {
                    continue;
                };
                HierarchyCommand::set_parent(child, parent).apply(world)?;
            }
        }
        report.restored = now.len();
        crate::world::refresh(world, self.next)?;
        Ok(report)
    }
}
