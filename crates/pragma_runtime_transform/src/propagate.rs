//! Propagation: `GlobalTransform` from `Transform` and the hierarchy, from what changed
//! (DECISIONS #21, #47).

use std::mem;

use crate::components::{Children, GlobalTransform, Parent, Transform};
use crate::core::pragma_core::jobs::{Grain, ThreadPool};
use crate::core::pragma_ecs::{Changed, Entity, Query, World};
use crate::core::{ExclusiveStep, RuntimeError};
use crate::hierarchy::{HierarchyDirty, HierarchyEvent, TransformConfig, parent_of};

/// What the last propagation did, a world resource rewritten by every run.
///
/// ```
/// use pragma_runtime_transform::TransformReport;
/// let report = TransformReport::default();
/// assert_eq!((report.roots, report.recomputed), (0, 0));
/// ```
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct TransformReport {
    /// Entities whose `Transform` or place in the hierarchy changed since the previous run.
    pub dirty: u32,
    /// Of those, the ones without a changed ancestor: the subtrees recomputed.
    pub roots: u32,
    /// Entities whose `GlobalTransform` was recomputed (the subtrees' sizes).
    pub recomputed: u32,
    /// Of those, the ones whose `GlobalTransform` actually changed (or was inserted).
    pub written: u32,
    /// Entities detached because their parent was despawned without `despawn_recursive`.
    pub detached: u32,
}

/// A share of the roots and its own buffers: lanes run in parallel and never share memory.
#[derive(Debug, Default)]
struct Lane {
    start: usize,
    end: usize,
    out: Vec<(Entity, GlobalTransform)>,
    walk: Vec<(Entity, GlobalTransform, usize)>,
    failed: bool,
}

impl Lane {
    /// Recomputes the subtrees of `roots[start..end]` into `out`, iteratively.
    fn run(&mut self, world: &World, roots: &[Entity], max_depth: usize) {
        self.out.clear();
        self.walk.clear();
        self.failed = false;
        let Some(share) = roots.get(self.start..self.end) else {
            return;
        };
        for &root in share {
            let Some(&local) = world.get::<Transform>(root) else {
                continue;
            };
            let global = match spatial_parent(world, root) {
                Some(parent) => world
                    .get::<GlobalTransform>(parent)
                    .copied()
                    .unwrap_or_default()
                    .mul_transform(local),
                None => GlobalTransform::from_affine(local.to_affine()),
            };
            if self.out.try_reserve(1).is_err() || self.walk.try_reserve(1).is_err() {
                self.failed = true;
                return;
            }
            self.out.push((root, global));
            self.walk.push((root, global, 0));
            while let Some((node, global, depth)) = self.walk.pop() {
                if depth >= max_depth {
                    continue;
                }
                let Some(children) = world.get::<Children>(node) else {
                    continue;
                };
                if self.out.try_reserve(children.len()).is_err()
                    || self.walk.try_reserve(children.len()).is_err()
                {
                    self.failed = true;
                    return;
                }
                for &child in children {
                    if parent_of(world, child) != Some(node) {
                        continue;
                    }
                    let Some(&local) = world.get::<Transform>(child) else {
                        continue;
                    };
                    let child_global = global.mul_transform(local);
                    self.out.push((child, child_global));
                    self.walk
                        .push((child, child_global, depth.saturating_add(1)));
                }
            }
        }
    }
}

/// The parent of `entity` if it is spatial (has a `Transform`); a child of a non-spatial
/// entity is positioned like a root.
fn spatial_parent(world: &World, entity: Entity) -> Option<Entity> {
    parent_of(world, entity).filter(|&p| world.get::<Transform>(p).is_some())
}

/// The propagation step (DECISIONS #21): the [`TransformModule`](crate::TransformModule) runs
/// it at the end of `PostUpdate`, after that phase's hierarchy step.
///
/// 1. **Repairs** what plain component commands can break (pragma_ecs has no despawn
///    detection yet, integration.md E4): an entity whose parent is no longer alive (or lost its
///    [`Children`]) is detached and becomes a root, with a [`HierarchyEvent::Detached`]; a
///    `Children` entry that is dead or no longer names this parent is dropped.
/// 2. **Collects** the entities whose `Transform` or `Parent` changed since the previous run
///    (kept `Query`s with `Changed<T>`), plus those that lost their parent, and drops every one
///    with a changed spatial ancestor.
/// 3. **Recomputes** each remaining subtree from its parent's current `GlobalTransform`,
///    iteratively (no recursion), the subtrees in parallel on the pool, each lane into its own
///    buffer.
/// 4. **Writes back** in a fixed order (the roots sorted by entity, each subtree in walk
///    order), only the values that changed, inserting `GlobalTransform` where it is missing.
///
/// A static world costs the repair pass and nothing else; the result does not depend on the
/// number of workers. An entity without `Transform` is not spatial: it gets no
/// `GlobalTransform` and its children are positioned like roots.
///
/// ```
/// use pragma_runtime_transform::core::pragma_core::prelude::{PoolConfig, ThreadPool};
/// use pragma_runtime_transform::core::pragma_ecs::World;
/// use pragma_runtime_transform::core::ExclusiveStep;
/// use pragma_runtime_transform::math::Vec3;
/// use pragma_runtime_transform::{GlobalTransform, Propagation, Transform, TransformConfig, set_parent};
///
/// let pool = ThreadPool::new(PoolConfig::default().with_workers(2))?;
/// let mut world = World::new();
/// let body = world.spawn_bundle((Transform::from_xyz(10.0, 0.0, 0.0),))?;
/// let hand = world.spawn_bundle((Transform::from_xyz(0.0, 1.0, 0.0),))?;
/// set_parent(&mut world, hand, body)?;
///
/// let mut propagation = Propagation::new(TransformConfig::default());
/// propagation.run(&mut world, &pool)?;
/// assert_eq!(world.get::<GlobalTransform>(hand).map(|g| g.translation()), Some(Vec3::new(10.0, 1.0, 0.0)));
///
/// // Only the body moves: its subtree is recomputed.
/// if let Some(t) = world.get_mut::<Transform>(body) { t.translation.x = 20.0; }
/// propagation.run(&mut world, &pool)?;
/// assert_eq!(world.get::<GlobalTransform>(hand).map(|g| g.translation().x), Some(20.0));
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug)]
pub struct Propagation {
    max_depth: usize,
    queries: Option<Queries>,
    dirty: Vec<Entity>,
    roots: Vec<Entity>,
    lanes: Vec<Lane>,
    detach: Vec<(Entity, Entity)>,
    prune: Vec<(Entity, Entity)>,
}

#[derive(Debug)]
struct Queries {
    transforms: Query<Entity, Changed<Transform>>,
    parents_changed: Query<Entity, Changed<Parent>>,
    parents: Query<(Entity, &'static Parent)>,
    children: Query<(Entity, &'static Children)>,
}

impl Queries {
    fn new() -> Result<Self, RuntimeError> {
        Ok(Self {
            transforms: Query::new()?,
            parents_changed: Query::new()?,
            parents: Query::new()?,
            children: Query::new()?,
        })
    }
}

/// Below this many roots the subtrees are computed on the calling thread.
const PARALLEL_ROOTS: usize = 64;
/// The most lanes a run splits its roots into.
const MAX_LANES: usize = 64;

fn oom(what: &'static str) -> impl Fn(std::collections::TryReserveError) -> RuntimeError {
    move |_| RuntimeError::OutOfMemory { what }
}

impl Propagation {
    /// A propagation step with the depth limit of `config`. Its queries start with no history,
    /// so the first run recomputes every entity with a `Transform`.
    ///
    /// ```
    /// use pragma_runtime_transform::{Propagation, TransformConfig};
    /// let _ = Propagation::new(TransformConfig::default());
    /// ```
    #[must_use]
    pub fn new(config: TransformConfig) -> Self {
        Self {
            max_depth: config.max_depth(),
            queries: None,
            dirty: Vec::new(),
            roots: Vec::new(),
            lanes: Vec::new(),
            detach: Vec::new(),
            prune: Vec::new(),
        }
    }

    /// Step 1: detach orphans, prune stale `Children` entries.
    fn repair(&mut self, world: &mut World, queries: &mut Queries) -> Result<u32, RuntimeError> {
        self.detach.clear();
        self.prune.clear();
        for (child, parent) in queries.parents.iter(world)? {
            let parent = parent.get();
            if !world.contains(parent) || world.get::<Children>(parent).is_none() {
                self.detach.try_reserve(1).map_err(oom("the repair list"))?;
                self.detach.push((child, parent));
            }
        }
        for (parent, children) in queries.children.iter(world)? {
            for &child in children {
                if !world.contains(child) || parent_of(world, child) != Some(parent) {
                    self.prune.try_reserve(1).map_err(oom("the repair list"))?;
                    self.prune.push((parent, child));
                }
            }
        }
        let mut detached = 0_u32;
        for &(child, parent) in &self.detach {
            self.dirty.try_reserve(1).map_err(oom("the dirty list"))?;
            world.remove::<Parent>(child)?;
            if let Some(children) = world.get_mut::<Children>(parent) {
                children.0.retain(|&c| c != child);
            }
            self.dirty.push(child);
            detached = detached.saturating_add(1);
            // A full event buffer loses the notice, not the repair.
            let _ = world.send_event(HierarchyEvent::Detached { child, parent });
        }
        for &(parent, child) in &self.prune {
            if let Some(children) = world.get_mut::<Children>(parent) {
                children.0.retain(|&c| c != child);
            }
            // A child whose `Parent` was removed with a plain command became a root.
            if world.contains(child) && parent_of(world, child).is_none() {
                self.dirty.try_reserve(1).map_err(oom("the dirty list"))?;
                self.dirty.push(child);
            }
        }
        Ok(detached)
    }
}

impl ExclusiveStep for Propagation {
    fn run(&mut self, world: &mut World, pool: &ThreadPool) -> Result<(), RuntimeError> {
        let mut queries = match self.queries.take() {
            Some(queries) => queries,
            None => Queries::new()?,
        };
        let result = self.propagate(world, pool, &mut queries);
        self.queries = Some(queries);
        result
    }
}

impl Propagation {
    fn propagate(
        &mut self,
        world: &mut World,
        pool: &ThreadPool,
        queries: &mut Queries,
    ) -> Result<(), RuntimeError> {
        // The entities the hierarchy commands made roots: swapped out, capacity kept.
        self.dirty.clear();
        if let Some(marked) = world.resource_mut::<HierarchyDirty>() {
            mem::swap(&mut marked.0, &mut self.dirty);
        }
        let detached = self.repair(world, queries)?;

        for entity in queries.transforms.iter(world)? {
            self.dirty.try_reserve(1).map_err(oom("the dirty list"))?;
            self.dirty.push(entity);
        }
        for entity in queries.parents_changed.iter(world)? {
            self.dirty.try_reserve(1).map_err(oom("the dirty list"))?;
            self.dirty.push(entity);
        }
        self.dirty.sort_unstable();
        self.dirty.dedup();
        self.dirty
            .retain(|&e| world.contains(e) && world.get::<Transform>(e).is_some());

        // Roots: dirty entities without a dirty spatial ancestor.
        self.roots.clear();
        self.roots
            .try_reserve(self.dirty.len())
            .map_err(oom("the propagation roots"))?;
        for &entity in &self.dirty {
            let mut covered = false;
            let mut current = entity;
            let mut steps = 0_usize;
            while let Some(up) = spatial_parent(world, current) {
                if self.dirty.binary_search(&up).is_ok() {
                    covered = true;
                    break;
                }
                steps = steps.saturating_add(1);
                if steps > self.max_depth {
                    break;
                }
                current = up;
            }
            if !covered {
                self.roots.push(entity);
            }
        }

        // Recompute, in lanes.
        let roots = self.roots.len();
        let lanes = if roots < PARALLEL_ROOTS || pool.workers() <= 1 {
            usize::from(roots > 0)
        } else {
            MAX_LANES.min(roots.div_ceil(PARALLEL_ROOTS / 2))
        };
        if self.lanes.len() < lanes {
            self.lanes
                .try_reserve(lanes.saturating_sub(self.lanes.len()))
                .map_err(oom("the propagation lanes"))?;
            self.lanes.resize_with(lanes, Lane::default);
        }
        let mut start = 0_usize;
        for (index, lane) in self.lanes.iter_mut().take(lanes).enumerate() {
            let end = roots
                .saturating_mul(index.saturating_add(1))
                .checked_div(lanes)
                .unwrap_or(roots);
            lane.start = start;
            lane.end = end;
            start = end;
        }
        let max_depth = self.max_depth;
        let active = self.lanes.get_mut(..lanes).unwrap_or_default();
        {
            let shared: &World = world;
            let roots = self.roots.as_slice();
            match active {
                [] => {}
                [lane] => lane.run(shared, roots, max_depth),
                lanes => pool
                    .parallel_for(lanes, Grain::Fixed(1), |lane| {
                        lane.run(shared, roots, max_depth);
                    })
                    .map_err(|error| RuntimeError::Panicked {
                        name: String::from("pragma.transform/propagate"),
                        message: error.to_string(),
                    })?,
            }
        }

        // Write back in lane order: the same order on any number of workers.
        let mut recomputed = 0_u32;
        let mut written = 0_u32;
        let mut failed = false;
        for lane in self.lanes.iter().take(lanes) {
            failed |= lane.failed;
            for &(entity, global) in &lane.out {
                recomputed = recomputed.saturating_add(1);
                match world.get::<GlobalTransform>(entity) {
                    Some(current) if *current == global => {}
                    Some(_) => {
                        if let Some(current) = world.get_mut::<GlobalTransform>(entity) {
                            *current = global;
                        }
                        written = written.saturating_add(1);
                    }
                    None => {
                        world.insert(entity, global)?;
                        written = written.saturating_add(1);
                    }
                }
            }
        }

        let report = TransformReport {
            dirty: u32::try_from(self.dirty.len()).unwrap_or(u32::MAX),
            roots: u32::try_from(roots).unwrap_or(u32::MAX),
            recomputed,
            written,
            detached,
        };
        match world.resource_mut::<TransformReport>() {
            Some(stored) => *stored = report,
            None => {
                world.insert_resource(report);
            }
        }
        if failed {
            // The subtrees of a lane that ran out of memory are retried by the next run.
            for lane in self.lanes.iter().take(lanes).filter(|l| l.failed) {
                let share = self.roots.get(lane.start..lane.end).unwrap_or_default();
                if let Some(marked) = world.resource_mut::<HierarchyDirty>()
                    && marked.0.try_reserve(share.len()).is_ok()
                {
                    marked.0.extend_from_slice(share);
                }
            }
            return Err(RuntimeError::OutOfMemory {
                what: "the propagation buffers",
            });
        }
        Ok(())
    }
}
