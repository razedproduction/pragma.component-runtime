//! Propagation against a sequential recursive oracle (roadmap M3), on 1 and 4 workers, through
//! random changes of transforms and of the hierarchy; repair of what plain commands break.
#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_precision_loss
)]

use pragma_runtime_transform::core::ExclusiveStep;
use pragma_runtime_transform::core::pragma_core::prelude::{PoolConfig, ThreadPool};
use pragma_runtime_transform::core::pragma_ecs::{Entity, EventCursor, Events, World};
use pragma_runtime_transform::math::{Affine3, Quat, Vec3};
use pragma_runtime_transform::{
    Children, GlobalTransform, HierarchyCommand, HierarchyEvent, Parent, Propagation, Transform,
    TransformConfig, TransformReport, set_parent,
};
use proptest::prelude::*;

/// The global transform by the definition, recursively: a root (or a child of a non-spatial
/// entity) is its local affine, a child is `parent * local`.
fn oracle(world: &World, entity: Entity) -> Option<Affine3> {
    let local = world.get::<Transform>(entity)?.to_affine();
    match world.get::<Parent>(entity).map(Parent::get) {
        Some(parent) if world.contains(parent) && world.get::<Transform>(parent).is_some() => {
            Some(oracle(world, parent)?.mul_affine(local))
        }
        _ => Some(local),
    }
}

fn assert_matches_oracle(world: &World, entities: &[Entity]) {
    for &e in entities.iter().filter(|e| world.contains(**e)) {
        let expected = oracle(world, e);
        let actual = world.get::<GlobalTransform>(e).map(GlobalTransform::affine);
        match expected {
            Some(expected) => assert_eq!(actual, Some(expected), "entity {e}"),
            None => assert_eq!(actual, None, "entity {e} has no Transform"),
        }
    }
}

#[derive(Debug, Clone)]
enum Op {
    Move(usize, f32, f32),
    SetParent(usize, usize),
    RemoveParent(usize),
    Despawn(usize),
    DespawnRecursive(usize),
    Propagate,
}

fn op() -> impl Strategy<Value = Op> {
    prop_oneof![
        6 => (0..32_usize, -4.0..4.0_f32, -1.0..1.0_f32).prop_map(|(e, x, r)| Op::Move(e, x, r)),
        6 => (0..32_usize, 0..32_usize).prop_map(|(a, b)| Op::SetParent(a, b)),
        1 => (0..32_usize).prop_map(Op::RemoveParent),
        1 => (0..32_usize).prop_map(Op::Despawn),
        1 => (0..32_usize).prop_map(Op::DespawnRecursive),
        3 => Just(Op::Propagate),
    ]
}

/// A world of 32 entities, every fourth one without `Transform` (non-spatial).
fn world() -> (World, Vec<Entity>) {
    let mut world = World::new();
    world.insert_resource(TransformConfig::default().with_max_depth(6));
    let entities = (0..32)
        .map(|i| {
            if i % 4 == 3 {
                world.spawn().unwrap()
            } else {
                world
                    .spawn_bundle((Transform::from_xyz(i as f32, 0.0, 0.0)
                        .with_scale(Vec3::splat(1.0 + i as f32 / 64.0)),))
                    .unwrap()
            }
        })
        .collect();
    (world, entities)
}

fn run(ops: &[Op], workers: usize) -> (World, Vec<Entity>) {
    let pool = ThreadPool::new(PoolConfig::default().with_workers(workers)).unwrap();
    let (mut world, entities) = world();
    let mut step = Propagation::new(TransformConfig::default().with_max_depth(6));
    for op in ops {
        match *op {
            Op::Move(e, x, r) => {
                if let Some(t) = world.get_mut::<Transform>(entities[e]) {
                    t.translation.y += x;
                    t.rotation = Quat::from_rotation_z(r);
                }
            }
            Op::SetParent(a, b) => {
                let _ = HierarchyCommand::set_parent(entities[a], entities[b]).apply(&mut world);
            }
            Op::RemoveParent(a) => {
                let _ = HierarchyCommand::remove_parent(entities[a]).apply(&mut world);
            }
            Op::Despawn(a) => {
                let _ = world.despawn(entities[a]);
            }
            Op::DespawnRecursive(a) => {
                let _ = HierarchyCommand::despawn_recursive(entities[a]).apply(&mut world);
            }
            Op::Propagate => {
                step.run(&mut world, &pool).unwrap();
                assert_matches_oracle(&world, &entities);
            }
        }
    }
    step.run(&mut world, &pool).unwrap();
    assert_matches_oracle(&world, &entities);
    // A second run without changes recomputes nothing.
    step.run(&mut world, &pool).unwrap();
    let report = *world.resource::<TransformReport>().unwrap();
    assert_eq!((report.dirty, report.recomputed, report.written), (0, 0, 0));
    (world, entities)
}

fn globals(world: &World, entities: &[Entity]) -> Vec<Option<[u32; 12]>> {
    entities
        .iter()
        .map(|&e| {
            world
                .get::<GlobalTransform>(e)
                .map(|g| g.affine().to_cols_array().map(f32::to_bits))
        })
        .collect()
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(128))]

    #[test]
    fn propagation_matches_the_oracle_on_any_worker_count(ops in prop::collection::vec(op(), 1..80)) {
        let (one, entities) = run(&ops, 1);
        let (four, _) = run(&ops, 4);
        prop_assert_eq!(globals(&one, &entities), globals(&four, &entities));
    }
}

/// Wide enough to take the parallel path: 400 moving roots with children.
#[test]
fn many_roots_in_parallel_match_the_oracle() {
    for workers in [1, 4] {
        let pool = ThreadPool::new(PoolConfig::default().with_workers(workers)).unwrap();
        let mut world = World::new();
        let mut all = Vec::new();
        for r in 0..400 {
            let root = world
                .spawn_bundle((Transform::from_xyz(r as f32, 0.0, 0.0),))
                .unwrap();
            all.push(root);
            for c in 0..5 {
                let child = world
                    .spawn_bundle((Transform::from_rotation(Quat::from_rotation_y(c as f32))
                        .with_translation(Vec3::Z),))
                    .unwrap();
                set_parent(&mut world, child, root).unwrap();
                all.push(child);
            }
        }
        let mut step = Propagation::new(TransformConfig::default());
        step.run(&mut world, &pool).unwrap();
        assert_matches_oracle(&world, &all);
        let report = *world.resource::<TransformReport>().unwrap();
        assert_eq!((report.roots, report.recomputed), (400, 2400));
        for (i, &e) in all.iter().enumerate().step_by(7) {
            world.get_mut::<Transform>(e).unwrap().translation.y = i as f32;
        }
        step.run(&mut world, &pool).unwrap();
        assert_matches_oracle(&world, &all);
    }
}

#[test]
fn a_moved_child_under_a_static_parent_is_propagated() {
    let pool = ThreadPool::new(PoolConfig::default().with_workers(1)).unwrap();
    let mut world = World::new();
    let parent = world
        .spawn_bundle((Transform::from_xyz(5.0, 0.0, 0.0),))
        .unwrap();
    let child = world.spawn_bundle((Transform::IDENTITY,)).unwrap();
    set_parent(&mut world, child, parent).unwrap();
    let mut step = Propagation::new(TransformConfig::default());
    step.run(&mut world, &pool).unwrap();
    world.get_mut::<Transform>(child).unwrap().translation.y = 2.0;
    step.run(&mut world, &pool).unwrap();
    let report = *world.resource::<TransformReport>().unwrap();
    assert_eq!((report.roots, report.recomputed, report.written), (1, 1, 1));
    assert_eq!(
        world.get::<GlobalTransform>(child).unwrap().translation(),
        Vec3::new(5.0, 2.0, 0.0)
    );
}

#[test]
fn plain_despawn_of_a_parent_detaches_its_children() {
    let pool = ThreadPool::new(PoolConfig::default().with_workers(1)).unwrap();
    let mut world = World::new();
    let parent = world
        .spawn_bundle((Transform::from_xyz(5.0, 0.0, 0.0),))
        .unwrap();
    let child = world
        .spawn_bundle((Transform::from_xyz(1.0, 0.0, 0.0),))
        .unwrap();
    set_parent(&mut world, child, parent).unwrap();
    let mut step = Propagation::new(TransformConfig::default());
    step.run(&mut world, &pool).unwrap();
    assert_eq!(
        world.get::<GlobalTransform>(child).unwrap().translation().x,
        6.0
    );

    world.despawn(parent).unwrap();
    step.run(&mut world, &pool).unwrap();
    assert!(world.get::<Parent>(child).is_none());
    assert_eq!(
        world.get::<GlobalTransform>(child).unwrap().translation().x,
        1.0
    );
    assert_eq!(world.resource::<TransformReport>().unwrap().detached, 1);
    let events = world.resource::<Events<HierarchyEvent>>().unwrap();
    let notices: Vec<_> = EventCursor::default().read(&events).cloned().collect();
    assert_eq!(notices, [HierarchyEvent::Detached { child, parent }]);
}

#[test]
fn plain_removal_of_parent_or_children_is_repaired() {
    let pool = ThreadPool::new(PoolConfig::default().with_workers(1)).unwrap();
    let mut world = World::new();
    let parent = world
        .spawn_bundle((Transform::from_xyz(5.0, 0.0, 0.0),))
        .unwrap();
    let [a, b] = [(); 2].map(|()| {
        world
            .spawn_bundle((Transform::from_xyz(1.0, 0.0, 0.0),))
            .unwrap()
    });
    set_parent(&mut world, a, parent).unwrap();
    set_parent(&mut world, b, parent).unwrap();
    let mut step = Propagation::new(TransformConfig::default());
    step.run(&mut world, &pool).unwrap();

    // `Parent` removed by hand: `a` becomes a root and leaves the list.
    world.remove::<Parent>(a).unwrap();
    step.run(&mut world, &pool).unwrap();
    assert_eq!(world.get::<Children>(parent).unwrap().as_slice(), [b]);
    assert_eq!(
        world.get::<GlobalTransform>(a).unwrap().translation().x,
        1.0
    );

    // `Children` removed by hand: `b` is detached.
    world.remove::<Children>(parent).unwrap();
    step.run(&mut world, &pool).unwrap();
    assert!(world.get::<Parent>(b).is_none());
    assert_eq!(
        world.get::<GlobalTransform>(b).unwrap().translation().x,
        1.0
    );
}

#[test]
fn global_transform_is_inserted_and_unchanged_values_are_not_written() {
    let pool = ThreadPool::new(PoolConfig::default().with_workers(1)).unwrap();
    let mut world = World::new();
    let e = world
        .spawn_bundle((Transform::from_xyz(1.0, 2.0, 3.0),))
        .unwrap();
    let mut step = Propagation::new(TransformConfig::default());
    step.run(&mut world, &pool).unwrap();
    assert!(world.get::<GlobalTransform>(e).is_some());
    // Touched but equal: recomputed, not written.
    let _ = world.get_mut::<Transform>(e);
    step.run(&mut world, &pool).unwrap();
    let report = *world.resource::<TransformReport>().unwrap();
    assert_eq!((report.recomputed, report.written), (1, 0));
}

#[test]
fn a_deep_chain_does_not_recurse() {
    let pool = ThreadPool::new(PoolConfig::default().with_workers(2)).unwrap();
    let mut world = World::new();
    world.insert_resource(TransformConfig::default().with_max_depth(100_000));
    let mut chain = vec![world.spawn_bundle((Transform::IDENTITY,)).unwrap()];
    for _ in 0..5_000 {
        let e = world
            .spawn_bundle((Transform::from_xyz(0.0, 1.0, 0.0),))
            .unwrap();
        set_parent(&mut world, e, *chain.last().unwrap()).unwrap();
        chain.push(e);
    }
    let mut step = Propagation::new(TransformConfig::default().with_max_depth(100_000));
    step.run(&mut world, &pool).unwrap();
    assert_eq!(
        world
            .get::<GlobalTransform>(*chain.last().unwrap())
            .unwrap()
            .translation()
            .y,
        5_000.0
    );
}
