//! Propagation (`docs/performance.md` §2, roadmap M3): a static level of 100k entities
//! (nothing changed), 10k of 100k moving in trees of depth ≤ 8, and a chain of 256 levels whose
//! root moves.
#![allow(
    missing_docs,
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::cast_precision_loss,
    clippy::indexing_slicing
)]

use std::hint::black_box;

use criterion::{Criterion, criterion_group, criterion_main};
use pragma_runtime_transform::core::ExclusiveStep;
use pragma_runtime_transform::core::pragma_core::prelude::{PoolConfig, ThreadPool};
use pragma_runtime_transform::core::pragma_ecs::{Entity, World};
use pragma_runtime_transform::math::Vec3;
use pragma_runtime_transform::{Propagation, Transform, TransformConfig, set_parent};

/// `trees` trees of `per_tree` entities, each a chain of 8 levels with siblings below.
fn level(trees: usize, per_tree: usize) -> (World, Vec<Entity>) {
    let mut world = World::new();
    let mut roots = Vec::new();
    for t in 0..trees {
        let root = world
            .spawn_bundle((Transform::from_xyz(t as f32, 0.0, 0.0),))
            .unwrap();
        roots.push(root);
        let mut chain = vec![root];
        for i in 1..per_tree {
            let e = world
                .spawn_bundle((Transform::from_xyz(0.0, 1.0, i as f32),))
                .unwrap();
            // Parent: one of the first 7 levels, so the depth stays ≤ 8.
            let parent = chain[(i - 1) % chain.len().min(7)];
            set_parent(&mut world, e, parent).unwrap();
            if chain.len() < 8 {
                chain.push(e);
            }
        }
    }
    (world, roots)
}

fn bench(c: &mut Criterion) {
    for workers in [1, 3] {
        let pool = ThreadPool::new(PoolConfig::default().with_workers(workers)).unwrap();

        let (mut world, roots) = level(1000, 100);
        let mut step = Propagation::new(TransformConfig::default());
        step.run(&mut world, &pool).unwrap();
        c.bench_function(&format!("static 100k, {workers} workers"), |b| {
            b.iter(|| step.run(black_box(&mut world), &pool).unwrap());
        });

        let mut x = 0.0_f32;
        c.bench_function(
            &format!("10k of 100k moving, depth 8, {workers} workers"),
            |b| {
                b.iter(|| {
                    x += 1.0;
                    for &root in roots.iter().step_by(10) {
                        if let Some(t) = world.get_mut::<Transform>(root) {
                            t.translation = Vec3::new(x, 0.0, 0.0);
                        }
                    }
                    step.run(black_box(&mut world), &pool).unwrap();
                });
            },
        );

        let mut world = World::new();
        let mut parent = world.spawn_bundle((Transform::IDENTITY,)).unwrap();
        let root = parent;
        for _ in 0..255 {
            let e = world
                .spawn_bundle((Transform::from_xyz(0.0, 1.0, 0.0),))
                .unwrap();
            set_parent(&mut world, e, parent).unwrap();
            parent = e;
        }
        let mut step = Propagation::new(TransformConfig::default());
        step.run(&mut world, &pool).unwrap();
        c.bench_function(
            &format!("chain of 256, root moving, {workers} workers"),
            |b| {
                b.iter(|| {
                    x += 1.0;
                    if let Some(t) = world.get_mut::<Transform>(root) {
                        t.translation.x = x;
                    }
                    step.run(black_box(&mut world), &pool).unwrap();
                });
            },
        );
    }
}

criterion_group!(benches, bench);
criterion_main!(benches);
