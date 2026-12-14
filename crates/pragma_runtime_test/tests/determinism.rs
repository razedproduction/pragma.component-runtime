//! The transform hierarchy in whole frames gives the same `GlobalTransform`s after every frame on
//! 1, 2 and 4 workers (DECISIONS #28, #47): systems move entities in parallel, hierarchy
//! commands reparent and despawn, propagation runs in lanes.
#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_precision_loss
)]

use pragma_runtime_test::app::App;
use pragma_runtime_test::app::core::pragma_ecs::{EcsError, Entity, EventWriter, Res, View};
use pragma_runtime_test::app::core::{
    BuildCx, Dependency, FixedTime, FrameTime, Module, Phase, RuntimeError, StartCx,
};
use pragma_runtime_test::transform::math::Quat;
use pragma_runtime_test::transform::{HierarchyCommand, Transform, TransformModule, set_parent};
use pragma_runtime_test::{TestApp, compare_workers, hash_transforms};

struct Spin(f32);

struct Roots(Vec<Entity>);

/// 300 trees of a root and 8 descendants; roots spin in `FixedUpdate`, children bob in
/// `Update`; every 7th frame a subtree moves to another root, every 13th one is despawned.
struct Orbits;

impl Module for Orbits {
    fn name(&self) -> &'static str {
        "orbits"
    }
    fn dependencies(&self) -> &[Dependency] {
        const DEPENDENCIES: &[Dependency] = &[Dependency::required(TransformModule::NAME)];
        DEPENDENCIES
    }
    fn build(&mut self, cx: &mut BuildCx<'_>) -> Result<(), RuntimeError> {
        cx.add_system(
            Phase::FixedUpdate,
            "spin",
            |mut nodes: View<(&mut Transform, &Spin)>,
             fixed: Res<FixedTime>|
             -> Result<(), EcsError> {
                nodes.par_for_each_mut(Default::default(), |(mut t, spin)| {
                    t.rotation *= Quat::from_rotation_y(spin.0 * fixed.dt_secs());
                })
            },
        )?;
        cx.add_system(
            Phase::Update,
            "bob",
            |mut nodes: View<&mut Transform>, time: Res<FrameTime>| -> Result<(), EcsError> {
                let phase = time.frame.get() as f32;
                for (i, mut t) in nodes.iter_mut()?.enumerate() {
                    if (i + time.frame.get() as usize).is_multiple_of(5) {
                        t.translation.y = (phase * 0.1 + i as f32).sin();
                    }
                }
                Ok(())
            },
        )?;
        cx.add_system(
            Phase::Update,
            "rearrange",
            |roots: Res<Roots>,
             time: Res<FrameTime>,
             mut hierarchy: EventWriter<HierarchyCommand>|
             -> Result<(), EcsError> {
                let frame = time.frame.get() as usize;
                let n = roots.0.len();
                if n == 0 {
                    return Ok(());
                }
                if frame % 7 == 3 {
                    hierarchy.send(HierarchyCommand::set_parent(
                        roots.0[frame % n],
                        roots.0[(frame * 31 + 1) % n],
                    ))?;
                }
                if frame % 13 == 5 {
                    hierarchy.send(HierarchyCommand::despawn_recursive(
                        roots.0[(frame * 17) % n],
                    ))?;
                }
                Ok(())
            },
        )?;
        Ok(())
    }
    fn start(&mut self, cx: &mut StartCx<'_>) -> Result<(), RuntimeError> {
        let world = cx.world();
        let mut roots = Vec::new();
        for r in 0..300 {
            let root = world.spawn_bundle((
                Transform::from_xyz(r as f32, 0.0, 0.0),
                Spin(0.5 + r as f32 * 0.01),
            ))?;
            roots.push(root);
            let mut parent = root;
            for c in 0..8 {
                let child = world
                    .spawn_bundle((Transform::from_xyz(0.0, 0.0, 1.0 + c as f32), Spin(-0.3)))?;
                set_parent(world, child, if c % 3 == 0 { root } else { parent })
                    .map_err(RuntimeError::from)?;
                parent = child;
            }
        }
        world.insert_resource(Roots(roots));
        Ok(())
    }
}

#[test]
fn transforms_hash_the_same_on_1_2_and_4_workers() {
    let history = compare_workers(
        &[1, 2, 4],
        60,
        |config| {
            App::builder(config)?
                .module(Orbits)?
                .module(TransformModule::default())
        },
        hash_transforms,
    )
    .unwrap();
    assert_eq!(history.len(), 60);
    // The world changes: not one hash repeated for the whole run.
    assert!(history.windows(2).any(|w| w[0] != w[1]));
}

#[test]
fn a_test_app_runs_the_hierarchy_without_faults() {
    let builder = App::builder(Default::default())
        .unwrap()
        .module(Orbits)
        .unwrap()
        .module(TransformModule::default())
        .unwrap();
    let mut test = TestApp::new(builder).unwrap();
    test.frames(40).unwrap();
    let report = test.report().unwrap();
    // Reparenting may be rejected (a cycle, a despawned target): only transform faults.
    for fault in &report.faults {
        assert_eq!(
            test.app().module_names().nth(fault.module.unwrap().index()),
            Some(TransformModule::NAME)
        );
    }
}
