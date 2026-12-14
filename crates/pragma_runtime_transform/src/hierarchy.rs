//! Hierarchy commands: the only way to change `Parent` and `Children` (DECISIONS #21, #47).

use std::fmt;
use std::mem;

use crate::components::{Children, Parent};
use crate::core::pragma_core::jobs::ThreadPool;
use crate::core::pragma_ecs::{EcsError, Entity, EventCursor, Events, World};
use crate::core::{ExclusiveStep, RuntimeError};

/// The settings of the transform hierarchy, a world resource (DECISIONS #21).
///
/// ```
/// use pragma_runtime_transform::TransformConfig;
///
/// let config = TransformConfig::default().with_max_depth(16);
/// assert_eq!(config.max_depth(), 16);
/// assert_eq!(TransformConfig::default().max_depth(), TransformConfig::DEFAULT_MAX_DEPTH);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TransformConfig {
    max_depth: usize,
}

impl Default for TransformConfig {
    fn default() -> Self {
        Self {
            max_depth: Self::DEFAULT_MAX_DEPTH,
        }
    }
}

impl TransformConfig {
    /// The default depth limit: 256 levels below a root.
    pub const DEFAULT_MAX_DEPTH: usize = 256;

    /// The deepest level an entity may have (a root is at depth 0). `set_parent` rejects a
    /// change that would put any entity of the moved subtree deeper. Must be at least 1.
    ///
    /// ```
    /// use pragma_runtime_transform::TransformConfig;
    /// assert_eq!(TransformConfig::default().with_max_depth(8).max_depth(), 8);
    /// ```
    #[must_use]
    pub const fn with_max_depth(mut self, max_depth: usize) -> Self {
        self.max_depth = max_depth;
        self
    }

    /// The depth limit.
    ///
    /// ```
    /// assert_eq!(pragma_runtime_transform::TransformConfig::default().max_depth(), 256);
    /// ```
    #[must_use]
    pub const fn max_depth(&self) -> usize {
        self.max_depth
    }

    /// Checks the settings.
    ///
    /// ```
    /// use pragma_runtime_transform::TransformConfig;
    /// assert!(TransformConfig::default().validate().is_ok());
    /// assert!(TransformConfig::default().with_max_depth(0).validate().is_err());
    /// ```
    ///
    /// # Errors
    ///
    /// [`RuntimeError::InvalidConfig`] for a `max_depth` of 0.
    pub const fn validate(&self) -> Result<(), RuntimeError> {
        if self.max_depth == 0 {
            return Err(RuntimeError::InvalidConfig {
                reason: "TransformConfig::max_depth must be at least 1",
            });
        }
        Ok(())
    }
}

/// Why a hierarchy command was rejected. A rejected command changes nothing.
///
/// ```
/// use pragma_runtime_transform::core::pragma_ecs::World;
/// use pragma_runtime_transform::{HierarchyError, set_parent};
///
/// let mut world = World::new();
/// let (a, b) = (world.spawn()?, world.spawn()?);
/// set_parent(&mut world, b, a)?;
/// assert_eq!(set_parent(&mut world, a, b), Err(HierarchyError::Cycle { child: a, parent: b }));
/// # Ok::<(), HierarchyError>(())
/// ```
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum HierarchyError {
    /// The entity is not alive.
    #[error("entity {entity} does not exist")]
    NoSuchEntity {
        /// The entity.
        entity: Entity,
    },
    /// `parent` is `child` itself or one of its descendants.
    #[error("making {parent} the parent of {child} would create a cycle")]
    Cycle {
        /// The entity that was to be moved.
        child: Entity,
        /// The parent it was to be moved under.
        parent: Entity,
    },
    /// The move would put an entity of `child`'s subtree deeper than the limit.
    #[error(
        "making {parent} the parent of {child} would put an entity at depth {depth}, over the limit of {max_depth}"
    )]
    TooDeep {
        /// The entity that was to be moved.
        child: Entity,
        /// The parent it was to be moved under.
        parent: Entity,
        /// The depth the deepest entity of the subtree would have had.
        depth: usize,
        /// The limit ([`TransformConfig::max_depth`]).
        max_depth: usize,
    },
    /// A list of the hierarchy could not grow.
    #[error("out of memory growing {what}")]
    OutOfMemory {
        /// The list.
        what: &'static str,
    },
    /// The world refused the change (out of memory); nothing was changed.
    #[error(transparent)]
    Ecs(#[from] EcsError),
}

impl From<HierarchyError> for RuntimeError {
    /// Out of memory and ECS errors keep their kind; the others become a
    /// [`RuntimeError::Custom`] with the message.
    ///
    /// ```
    /// use pragma_runtime_transform::HierarchyError;
    /// use pragma_runtime_transform::core::RuntimeError;
    ///
    /// let error = RuntimeError::from(HierarchyError::OutOfMemory { what: "children" });
    /// assert!(error.is_out_of_memory());
    /// ```
    fn from(error: HierarchyError) -> Self {
        match error {
            HierarchyError::OutOfMemory { what } => Self::OutOfMemory { what },
            HierarchyError::Ecs(error) => Self::Ecs(error),
            other => Self::custom(other),
        }
    }
}

/// A change of the hierarchy, sent by systems as an event (`EventWriter<HierarchyCommand>`)
/// and applied by the [`TransformModule`](crate::TransformModule)'s exclusive step at the end
/// of the phase it was sent in (DECISIONS #21, #33). Code with the world (an exclusive step, a
/// tool between frames) calls [`apply`](Self::apply) or the functions directly.
///
/// A rejected command is published as [`HierarchyEvent::Rejected`] and recorded as a fault in
/// the frame's report.
///
/// ```
/// use pragma_runtime_transform::core::pragma_ecs::{EcsError, EventWriter, Res};
/// use pragma_runtime_transform::HierarchyCommand;
/// # use pragma_runtime_transform::core::pragma_ecs::Entity;
///
/// struct Pickup { item: Entity, hand: Entity }
///
/// fn pick_up(pickup: Res<Pickup>, mut hierarchy: EventWriter<HierarchyCommand>) -> Result<(), EcsError> {
///     hierarchy.send(HierarchyCommand::set_parent(pickup.item, pickup.hand))
/// }
/// # let _ = pick_up;
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum HierarchyCommand {
    /// [`set_parent`].
    SetParent {
        /// The entity to move.
        child: Entity,
        /// Its new parent.
        parent: Entity,
    },
    /// [`remove_parent`].
    RemoveParent {
        /// The entity that becomes a root.
        child: Entity,
    },
    /// [`despawn_recursive`].
    DespawnRecursive {
        /// The root of the subtree to despawn.
        entity: Entity,
    },
}

impl HierarchyCommand {
    /// Moves `child` under `parent`.
    ///
    /// ```
    /// # use pragma_runtime_transform::core::pragma_ecs::World;
    /// use pragma_runtime_transform::HierarchyCommand;
    /// # let mut world = World::new();
    /// # let (a, b) = (world.spawn()?, world.spawn()?);
    /// assert_eq!(HierarchyCommand::set_parent(a, b), HierarchyCommand::SetParent { child: a, parent: b });
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub const fn set_parent(child: Entity, parent: Entity) -> Self {
        Self::SetParent { child, parent }
    }

    /// Makes `child` a root.
    ///
    /// ```
    /// # use pragma_runtime_transform::core::pragma_ecs::World;
    /// use pragma_runtime_transform::HierarchyCommand;
    /// # let mut world = World::new();
    /// # let a = world.spawn()?;
    /// assert_eq!(HierarchyCommand::remove_parent(a), HierarchyCommand::RemoveParent { child: a });
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub const fn remove_parent(child: Entity) -> Self {
        Self::RemoveParent { child }
    }

    /// Despawns `entity` and its descendants.
    ///
    /// ```
    /// # use pragma_runtime_transform::core::pragma_ecs::World;
    /// use pragma_runtime_transform::HierarchyCommand;
    /// # let mut world = World::new();
    /// # let a = world.spawn()?;
    /// assert_eq!(HierarchyCommand::despawn_recursive(a), HierarchyCommand::DespawnRecursive { entity: a });
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub const fn despawn_recursive(entity: Entity) -> Self {
        Self::DespawnRecursive { entity }
    }

    /// Applies the command to `world` now.
    ///
    /// ```
    /// use pragma_runtime_transform::core::pragma_ecs::World;
    /// use pragma_runtime_transform::{HierarchyCommand, Parent};
    ///
    /// let mut world = World::new();
    /// let (a, b) = (world.spawn()?, world.spawn()?);
    /// HierarchyCommand::set_parent(a, b).apply(&mut world)?;
    /// assert!(world.get::<Parent>(a).is_some());
    /// HierarchyCommand::despawn_recursive(b).apply(&mut world)?;
    /// assert!(!world.contains(a));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Errors
    ///
    /// The errors of [`set_parent`], [`remove_parent`] and [`despawn_recursive`].
    pub fn apply(self, world: &mut World) -> Result<(), HierarchyError> {
        let mut scratch = Scratch::default();
        self.apply_with(world, &mut scratch)
    }

    pub(crate) fn apply_with(
        self,
        world: &mut World,
        scratch: &mut Scratch,
    ) -> Result<(), HierarchyError> {
        match self {
            Self::SetParent { child, parent } => set_parent_with(world, child, parent, scratch),
            Self::RemoveParent { child } => remove_parent(world, child),
            Self::DespawnRecursive { entity } => {
                despawn_recursive_with(world, entity, scratch).map(|_| ())
            }
        }
    }
}

/// What the hierarchy step reports, as an event: a rejected command, or an entity detached
/// because its parent was despawned without [`despawn_recursive`].
///
/// ```
/// use pragma_runtime_transform::core::pragma_ecs::World;
/// use pragma_runtime_transform::{HierarchyCommand, HierarchyError, HierarchyEvent};
///
/// let mut world = World::new();
/// let a = world.spawn()?;
/// let event = HierarchyEvent::Rejected {
///     command: HierarchyCommand::set_parent(a, a),
///     error: HierarchyError::Cycle { child: a, parent: a },
/// };
/// assert!(event.to_string().contains("cycle"));
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum HierarchyEvent {
    /// A command sent as an event was rejected; nothing was changed.
    Rejected {
        /// The command.
        command: HierarchyCommand,
        /// Why.
        error: HierarchyError,
    },
    /// `child`'s parent was despawned with a plain `despawn` (or lost its `Children`): `child`
    /// became a root.
    Detached {
        /// The entity that became a root.
        child: Entity,
        /// The parent it had.
        parent: Entity,
    },
}

impl fmt::Display for HierarchyEvent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Rejected { command, error } => write!(f, "{command:?} rejected: {error}"),
            Self::Detached { child, parent } => {
                write!(f, "{child} detached from despawned parent {parent}")
            }
        }
    }
}

/// Entities whose position in the hierarchy changed in a way `Changed<Parent>` cannot show
/// (a removed parent): roots for the next propagation.
#[derive(Debug, Default)]
pub(crate) struct HierarchyDirty(pub(crate) Vec<Entity>);

/// The cursor of the hierarchy steps over `Events<HierarchyCommand>`, shared by the steps of
/// every phase so a command is applied once.
#[derive(Debug, Default)]
pub(crate) struct CommandCursor(EventCursor<HierarchyCommand>);

/// Reusable lists for the hierarchy walks.
#[derive(Debug, Default)]
pub(crate) struct Scratch {
    walk: Vec<(Entity, usize)>,
    list: Vec<Entity>,
}

fn oom(what: &'static str) -> impl Fn(std::collections::TryReserveError) -> HierarchyError {
    move |_| HierarchyError::OutOfMemory { what }
}

pub(crate) fn parent_of(world: &World, entity: Entity) -> Option<Entity> {
    world.get::<Parent>(entity).map(Parent::get)
}

fn max_depth(world: &World) -> usize {
    world
        .resource::<crate::TransformConfig>()
        .map_or(TransformConfig::DEFAULT_MAX_DEPTH, |c| c.max_depth)
}

fn alive(world: &World, entity: Entity) -> Result<(), HierarchyError> {
    if world.contains(entity) {
        Ok(())
    } else {
        Err(HierarchyError::NoSuchEntity { entity })
    }
}

/// The number of ancestors of `entity` (0 for a root), bounded by `limit + 1`.
fn depth_of(world: &World, entity: Entity, limit: usize) -> usize {
    let mut depth = 0_usize;
    let mut current = entity;
    while let Some(up) = parent_of(world, current) {
        depth = depth.saturating_add(1);
        if depth > limit {
            break;
        }
        current = up;
    }
    depth
}

/// The depth of an entity in the hierarchy: the number of its ancestors, 0 for a root.
///
/// ```
/// use pragma_runtime_transform::core::pragma_ecs::World;
/// use pragma_runtime_transform::{depth, set_parent};
///
/// let mut world = World::new();
/// let (a, b, c) = (world.spawn()?, world.spawn()?, world.spawn()?);
/// set_parent(&mut world, b, a)?;
/// set_parent(&mut world, c, b)?;
/// assert_eq!((depth(&world, a), depth(&world, c)), (0, 2));
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[must_use]
pub fn depth(world: &World, entity: Entity) -> usize {
    depth_of(world, entity, max_depth(world))
}

/// The height of `root`'s subtree (0 for a leaf); bounded by the world's size.
fn height_of(
    world: &World,
    root: Entity,
    walk: &mut Vec<(Entity, usize)>,
) -> Result<usize, HierarchyError> {
    walk.clear();
    walk.try_reserve(1).map_err(oom("the hierarchy walk"))?;
    walk.push((root, 0));
    let mut height = 0_usize;
    let mut visited = 0_usize;
    while let Some((node, level)) = walk.pop() {
        height = height.max(level);
        visited = visited.saturating_add(1);
        if visited > world.len() {
            break;
        }
        if let Some(children) = world.get::<Children>(node) {
            walk.try_reserve(children.len())
                .map_err(oom("the hierarchy walk"))?;
            for &child in children {
                if parent_of(world, child) == Some(node) {
                    walk.push((child, level.saturating_add(1)));
                }
            }
        }
    }
    Ok(height)
}

/// Moves `child` under `parent`, at the end of `parent`'s [`Children`]. Setting the parent it
/// already has does nothing.
///
/// ```
/// use pragma_runtime_transform::core::pragma_ecs::World;
/// use pragma_runtime_transform::{Children, HierarchyError, Parent, TransformConfig, set_parent};
///
/// let mut world = World::new();
/// world.insert_resource(TransformConfig::default().with_max_depth(1));
/// let (a, b, c) = (world.spawn()?, world.spawn()?, world.spawn()?);
/// set_parent(&mut world, b, a)?;
/// assert_eq!(world.get::<Children>(a).map(Children::as_slice), Some(&[b][..]));
/// assert!(matches!(set_parent(&mut world, c, b), Err(HierarchyError::TooDeep { depth: 2, .. })));
/// assert!(world.get::<Parent>(c).is_none()); // rejected: nothing changed
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
///
/// # Errors
///
/// [`HierarchyError::NoSuchEntity`] if either is not alive; [`HierarchyError::Cycle`] if
/// `parent` is `child` or one of its descendants; [`HierarchyError::TooDeep`] if an entity of
/// `child`'s subtree would end up deeper than [`TransformConfig::max_depth`] (the world's
/// resource, or the default); out of memory. On an error nothing is changed.
pub fn set_parent(world: &mut World, child: Entity, parent: Entity) -> Result<(), HierarchyError> {
    set_parent_with(world, child, parent, &mut Scratch::default())
}

fn set_parent_with(
    world: &mut World,
    child: Entity,
    parent: Entity,
    scratch: &mut Scratch,
) -> Result<(), HierarchyError> {
    alive(world, child)?;
    alive(world, parent)?;
    if child == parent {
        return Err(HierarchyError::Cycle { child, parent });
    }
    let old = parent_of(world, child);
    if old == Some(parent) {
        return Ok(());
    }
    let limit = max_depth(world);
    // A cycle: `child` is an ancestor of `parent`.
    let mut parent_depth = 0_usize;
    let mut current = parent;
    while let Some(up) = parent_of(world, current) {
        if up == child {
            return Err(HierarchyError::Cycle { child, parent });
        }
        parent_depth = parent_depth.saturating_add(1);
        if parent_depth > limit {
            break;
        }
        current = up;
    }
    let height = height_of(world, child, &mut scratch.walk)?;
    let depth = parent_depth.saturating_add(1).saturating_add(height);
    if depth > limit {
        return Err(HierarchyError::TooDeep {
            child,
            parent,
            depth,
            max_depth: limit,
        });
    }

    // Everything that can fail first: room in the new parent's list, then the `Parent`.
    if world.get::<Children>(parent).is_none() {
        world.insert(parent, Children(Vec::new()))?;
    }
    if let Some(children) = world.get_mut::<Children>(parent) {
        children
            .0
            .try_reserve(1)
            .map_err(oom("the children of an entity"))?;
    }
    world.insert(child, Parent(parent))?;
    // Nothing fails from here on.
    if let Some(old) = old {
        detach_from(world, old, child);
    }
    if let Some(children) = world.get_mut::<Children>(parent) {
        children.0.push(child);
    }
    Ok(())
}

/// Removes `child` from `parent`'s list, keeping the order of the others.
fn detach_from(world: &mut World, parent: Entity, child: Entity) {
    if let Some(children) = world.get_mut::<Children>(parent) {
        children.0.retain(|&c| c != child);
    }
}

/// Marks `entity` as a root for the next propagation.
fn reserve_dirty(world: &mut World) -> Result<(), HierarchyError> {
    if !world.contains_resource::<HierarchyDirty>() {
        world.insert_resource(HierarchyDirty::default());
    }
    if let Some(dirty) = world.resource_mut::<HierarchyDirty>() {
        dirty
            .0
            .try_reserve(1)
            .map_err(oom("the propagation's dirty list"))?;
    }
    Ok(())
}

pub(crate) fn mark_dirty(world: &mut World, entity: Entity) {
    if let Some(dirty) = world.resource_mut::<HierarchyDirty>() {
        dirty.0.push(entity);
    }
}

/// Makes `child` a root: removes its [`Parent`] and takes it out of its parent's
/// [`Children`]. An entity without a parent is left as it is.
///
/// ```
/// use pragma_runtime_transform::core::pragma_ecs::World;
/// use pragma_runtime_transform::{Parent, remove_parent, set_parent};
///
/// let mut world = World::new();
/// let (a, b) = (world.spawn()?, world.spawn()?);
/// set_parent(&mut world, b, a)?;
/// remove_parent(&mut world, b)?;
/// assert!(world.get::<Parent>(b).is_none());
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
///
/// # Errors
///
/// [`HierarchyError::NoSuchEntity`]; out of memory. On an error nothing is changed.
pub fn remove_parent(world: &mut World, child: Entity) -> Result<(), HierarchyError> {
    alive(world, child)?;
    let Some(old) = parent_of(world, child) else {
        return Ok(());
    };
    reserve_dirty(world)?;
    world.remove::<Parent>(child)?;
    detach_from(world, old, child);
    mark_dirty(world, child);
    Ok(())
}

/// Despawns `entity` and every descendant, and takes `entity` out of its parent's
/// [`Children`]. Returns the number of entities despawned.
///
/// ```
/// use pragma_runtime_transform::core::pragma_ecs::World;
/// use pragma_runtime_transform::{Children, despawn_recursive, set_parent};
///
/// let mut world = World::new();
/// let (root, arm, hand) = (world.spawn()?, world.spawn()?, world.spawn()?);
/// set_parent(&mut world, arm, root)?;
/// set_parent(&mut world, hand, arm)?;
/// assert_eq!(despawn_recursive(&mut world, arm)?, 2);
/// assert!(!world.contains(hand));
/// assert_eq!(world.get::<Children>(root).map(Children::len), Some(0));
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
///
/// # Errors
///
/// [`HierarchyError::NoSuchEntity`]; out of memory while collecting the subtree (nothing is
/// changed then).
pub fn despawn_recursive(world: &mut World, entity: Entity) -> Result<usize, HierarchyError> {
    despawn_recursive_with(world, entity, &mut Scratch::default())
}

fn despawn_recursive_with(
    world: &mut World,
    entity: Entity,
    scratch: &mut Scratch,
) -> Result<usize, HierarchyError> {
    alive(world, entity)?;
    let list = &mut scratch.list;
    list.clear();
    list.try_reserve(1).map_err(oom("the despawn list"))?;
    list.push(entity);
    let mut next = 0_usize;
    while let Some(&node) = list.get(next) {
        next = next.saturating_add(1);
        if list.len() > world.len() {
            break;
        }
        if let Some(children) = world.get::<Children>(node) {
            list.try_reserve(children.len())
                .map_err(oom("the despawn list"))?;
            for &child in children {
                if world.contains(child) && parent_of(world, child) == Some(node) {
                    list.push(child);
                }
            }
        }
    }
    if let Some(parent) = parent_of(world, entity) {
        detach_from(world, parent, entity);
    }
    let mut despawned = 0_usize;
    for &node in list.iter() {
        if world.despawn(node).is_ok() {
            despawned = despawned.saturating_add(1);
        }
    }
    list.clear();
    Ok(despawned)
}

/// The exclusive step that applies the [`HierarchyCommand`]s systems sent: the
/// [`TransformModule`](crate::TransformModule) runs one at the end of every phase. The steps
/// share one cursor (a world resource), so a command is applied once, by the first step after
/// it was published.
///
/// A rejected command is published as [`HierarchyEvent::Rejected`]; the step then returns an
/// error naming the first one, which the app records as a fault of the transform module.
///
/// ```
/// use pragma_runtime_transform::core::pragma_core::prelude::{PoolConfig, ThreadPool};
/// use pragma_runtime_transform::core::pragma_ecs::World;
/// use pragma_runtime_transform::core::ExclusiveStep;
/// use pragma_runtime_transform::{HierarchyCommand, HierarchyStep, Parent};
///
/// let pool = ThreadPool::new(PoolConfig::default().with_workers(1))?;
/// let mut world = World::new();
/// let (a, b) = (world.spawn()?, world.spawn()?);
/// world.send_event(HierarchyCommand::set_parent(a, b))?;
/// HierarchyStep::new().run(&mut world, &pool)?;
/// assert_eq!(world.get::<Parent>(a).map(Parent::get), Some(b));
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug, Default)]
pub struct HierarchyStep {
    pending: Vec<HierarchyCommand>,
    scratch: Scratch,
}

impl HierarchyStep {
    /// A step with empty buffers.
    ///
    /// ```
    /// let _ = pragma_runtime_transform::HierarchyStep::new();
    /// ```
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }
}

impl ExclusiveStep for HierarchyStep {
    fn run(&mut self, world: &mut World, _: &ThreadPool) -> Result<(), RuntimeError> {
        self.pending.clear();
        let mut cursor = CommandCursor::default();
        if let Some(shared) = world.resource_mut::<CommandCursor>() {
            mem::swap(shared, &mut cursor);
        }
        let read = match world.resource::<Events<HierarchyCommand>>() {
            None => Ok(()),
            Some(events) => {
                let unread = cursor.0.unread(&events);
                if unread == 0 {
                    Ok(())
                } else {
                    match self.pending.try_reserve(unread) {
                        Ok(()) => {
                            self.pending.extend(cursor.0.read(&events).copied());
                            Ok(())
                        }
                        Err(_) => Err(RuntimeError::OutOfMemory {
                            what: "the hierarchy commands",
                        }),
                    }
                }
            }
        };
        match world.resource_mut::<CommandCursor>() {
            Some(shared) => mem::swap(shared, &mut cursor),
            None => {
                world.insert_resource(cursor);
            }
        }
        read?;
        if self.pending.is_empty() {
            return Ok(());
        }
        let mut rejected = 0_usize;
        let mut first = None;
        let pending = mem::take(&mut self.pending);
        for &command in &pending {
            if let Err(error) = command.apply_with(world, &mut self.scratch) {
                rejected = rejected.saturating_add(1);
                if first.is_none() {
                    first = Some(error.clone());
                }
                // Losing the notice to a full event buffer still leaves the fault below.
                let _ = world.send_event(HierarchyEvent::Rejected { command, error });
            }
        }
        self.pending = pending;
        match first {
            None => Ok(()),
            Some(error) => Err(RuntimeError::custom(format_args!(
                "{rejected} hierarchy command(s) rejected; the first: {error}"
            ))),
        }
    }
}
