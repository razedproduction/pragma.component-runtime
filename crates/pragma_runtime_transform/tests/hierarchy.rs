//! Invariants of the hierarchy under random command sequences (roadmap M3): no cycle is ever
//! built, `Parent` and `Children` always agree, no entity is deeper than the limit, and a
//! rejected command changes nothing.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]

use std::collections::BTreeMap;

use pragma_runtime_transform::core::pragma_ecs::{Entity, World};
use pragma_runtime_transform::{
    Children, HierarchyCommand, HierarchyError, Parent, TransformConfig, depth,
};
use proptest::prelude::*;

#[derive(Debug, Clone)]
enum Op {
    SetParent(usize, usize),
    RemoveParent(usize),
    Despawn(usize),
    DespawnRecursive(usize),
}

fn op() -> impl Strategy<Value = Op> {
    prop_oneof![
        8 => (0..24_usize, 0..24_usize).prop_map(|(a, b)| Op::SetParent(a, b)),
        2 => (0..24_usize).prop_map(Op::RemoveParent),
        1 => (0..24_usize).prop_map(Op::Despawn),
        1 => (0..24_usize).prop_map(Op::DespawnRecursive),
    ]
}

/// The hierarchy as plain data, for comparing before and after a rejected command.
fn snapshot(world: &World, entities: &[Entity]) -> BTreeMap<Entity, (Option<Entity>, Vec<Entity>)> {
    entities
        .iter()
        .filter(|e| world.contains(**e))
        .map(|&e| {
            (
                e,
                (
                    world.get::<Parent>(e).map(Parent::get),
                    world
                        .get::<Children>(e)
                        .map(|c| c.as_slice().to_vec())
                        .unwrap_or_default(),
                ),
            )
        })
        .collect()
}

/// Every invariant the commands keep, for the entities alive (a plain `despawn` may leave
/// dangling references, which only the propagation step repairs; they are skipped here).
fn check(world: &World, entities: &[Entity], max_depth: usize) {
    for &e in entities.iter().filter(|e| world.contains(**e)) {
        if let Some(parent) = world.get::<Parent>(e).map(Parent::get)
            && world.contains(parent)
        {
            let children = world
                .get::<Children>(parent)
                .expect("a parent has Children");
            assert_eq!(
                children.iter().filter(|c| **c == e).count(),
                1,
                "a child is listed once by its parent"
            );
        }
        if let Some(children) = world.get::<Children>(e) {
            for &c in children {
                if world.contains(c) {
                    assert_eq!(world.get::<Parent>(c).map(Parent::get), Some(e));
                }
            }
        }
        // No cycle: walking up ends within the limit.
        let mut steps = 0;
        let mut current = e;
        while let Some(up) = world.get::<Parent>(current).map(Parent::get) {
            assert_ne!(up, e, "a cycle through {e}");
            steps += 1;
            assert!(steps <= max_depth, "{e} is deeper than {max_depth}");
            if !world.contains(up) {
                break;
            }
            current = up;
        }
        assert!(depth(world, e) <= max_depth);
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    #[test]
    fn random_commands_keep_the_hierarchy_valid(ops in prop::collection::vec(op(), 1..120), max_depth in 1..6_usize) {
        let mut world = World::new();
        world.insert_resource(TransformConfig::default().with_max_depth(max_depth));
        let entities: Vec<Entity> = (0..24).map(|_| world.spawn().unwrap()).collect();
        for op in ops {
            let before = snapshot(&world, &entities);
            let result = match op {
                Op::SetParent(a, b) => HierarchyCommand::set_parent(entities[a], entities[b]).apply(&mut world),
                Op::RemoveParent(a) => HierarchyCommand::remove_parent(entities[a]).apply(&mut world),
                Op::DespawnRecursive(a) => HierarchyCommand::despawn_recursive(entities[a]).apply(&mut world),
                Op::Despawn(a) => {
                    // A plain despawn: allowed, and the only way to leave a dangling `Parent`.
                    let _ = world.despawn(entities[a]);
                    Ok(())
                }
            };
            match result {
                Ok(()) => {}
                Err(error) => {
                    let expected = matches!(
                        error,
                        HierarchyError::Cycle { .. }
                            | HierarchyError::TooDeep { .. }
                            | HierarchyError::NoSuchEntity { .. }
                    );
                    prop_assert!(expected, "unexpected error {}", error);
                    prop_assert_eq!(&before, &snapshot(&world, &entities), "a rejected command changed the hierarchy");
                }
            }
            check(&world, &entities, max_depth);
        }
    }
}

#[test]
fn each_rejection_has_its_error() {
    let mut world = World::new();
    world.insert_resource(TransformConfig::default().with_max_depth(2));
    let [a, b, c, d] = [(); 4].map(|()| world.spawn().unwrap());
    HierarchyCommand::set_parent(b, a)
        .apply(&mut world)
        .unwrap();
    HierarchyCommand::set_parent(c, b)
        .apply(&mut world)
        .unwrap();
    assert_eq!(
        HierarchyCommand::set_parent(a, a).apply(&mut world),
        Err(HierarchyError::Cycle {
            child: a,
            parent: a
        })
    );
    assert_eq!(
        HierarchyCommand::set_parent(a, c).apply(&mut world),
        Err(HierarchyError::Cycle {
            child: a,
            parent: c
        })
    );
    assert_eq!(
        HierarchyCommand::set_parent(d, c).apply(&mut world),
        Err(HierarchyError::TooDeep {
            child: d,
            parent: c,
            depth: 3,
            max_depth: 2
        })
    );
    // Moving a subtree counts its height: b (height 1) under d (a root) is fine, under a
    // depth-1 entity too, but not deeper.
    HierarchyCommand::set_parent(d, a)
        .apply(&mut world)
        .unwrap();
    assert!(matches!(
        HierarchyCommand::set_parent(b, d).apply(&mut world),
        Err(HierarchyError::TooDeep { depth: 3, .. })
    ));
    world.despawn(d).unwrap();
    assert_eq!(
        HierarchyCommand::set_parent(b, d).apply(&mut world),
        Err(HierarchyError::NoSuchEntity { entity: d })
    );
    assert_eq!(
        HierarchyCommand::remove_parent(d).apply(&mut world),
        Err(HierarchyError::NoSuchEntity { entity: d })
    );
    assert_eq!(
        HierarchyCommand::despawn_recursive(d).apply(&mut world),
        Err(HierarchyError::NoSuchEntity { entity: d })
    );
}

#[test]
fn reparenting_keeps_the_order_of_the_others() {
    let mut world = World::new();
    let [root, other, a, b, c] = [(); 5].map(|()| world.spawn().unwrap());
    for e in [a, b, c] {
        HierarchyCommand::set_parent(e, root)
            .apply(&mut world)
            .unwrap();
    }
    HierarchyCommand::set_parent(b, other)
        .apply(&mut world)
        .unwrap();
    assert_eq!(world.get::<Children>(root).unwrap().as_slice(), [a, c]);
    HierarchyCommand::set_parent(b, root)
        .apply(&mut world)
        .unwrap();
    assert_eq!(world.get::<Children>(root).unwrap().as_slice(), [a, c, b]);
    assert!(world.get::<Children>(other).unwrap().is_empty());
}
