//! `TransformModule` in the frame (DECISIONS #21, #47): hierarchy commands sent by systems take
//! effect at the end of their phase, `GlobalTransform` is current from `Extract` on, a rejected
//! command is a fault of the transform module and a `HierarchyEvent`.
#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]

use std::sync::{Arc, Mutex};

use pragma_runtime_test::app::core::pragma_ecs::{
    EcsError, Entity, EventCursor, EventWriter, Events, Res, View,
};
use pragma_runtime_test::app::core::{
    BuildCx, Dependency, FaultUnit, Module, Phase, RuntimeError, StartCx,
};
use pragma_runtime_test::app::{App, AppConfig};
use pragma_runtime_test::transform::math::Vec3;
use pragma_runtime_test::transform::{
    GlobalTransform, HierarchyCommand, HierarchyError, HierarchyEvent, Parent, Transform,
    TransformModule,
};

#[derive(Clone, Copy)]
struct Rig {
    body: Entity,
    hand: Entity,
}

type Seen = Arc<Mutex<Vec<(u64, Option<Vec3>, bool)>>>;

/// Frame 1: `Update` attaches the hand to the body; `Extract` sees the hand's world position.
/// Frame 3: `Update` asks for a cycle.
struct Game(Seen);

impl Module for Game {
    fn name(&self) -> &'static str {
        "game"
    }
    fn dependencies(&self) -> &[Dependency] {
        const DEPENDENCIES: &[Dependency] = &[Dependency::required(TransformModule::NAME)];
        DEPENDENCIES
    }
    fn build(&mut self, cx: &mut BuildCx<'_>) -> Result<(), RuntimeError> {
        cx.add_system(
            Phase::Update,
            "attach",
            |rig: Res<Rig>,
             time: Res<pragma_runtime_test::app::core::FrameTime>,
             mut hierarchy: EventWriter<HierarchyCommand>|
             -> Result<(), EcsError> {
                match time.frame.get() {
                    1 => hierarchy.send(HierarchyCommand::set_parent(rig.hand, rig.body)),
                    3 => hierarchy.send(HierarchyCommand::set_parent(rig.body, rig.hand)),
                    _ => Ok(()),
                }
            },
        )?;
        let seen = Arc::clone(&self.0);
        cx.add_system(
            Phase::Extract,
            "look",
            move |rig: Res<Rig>,
                  time: Res<pragma_runtime_test::app::core::FrameTime>,
                  mut hands: View<(&GlobalTransform, Option<&Parent>)>|
                  -> Result<(), EcsError> {
                let _ = rig;
                let mut seen = seen.lock().unwrap();
                for (global, parent) in hands.iter()? {
                    if global.translation().y == 1.0 || global.translation().y == 11.0 {
                        seen.push((
                            time.frame.get(),
                            Some(global.translation()),
                            parent.is_some(),
                        ));
                    }
                }
                Ok(())
            },
        )?;
        Ok(())
    }
    fn start(&mut self, cx: &mut StartCx<'_>) -> Result<(), RuntimeError> {
        let world = cx.world();
        let body = world.spawn_bundle((Transform::from_xyz(0.0, 10.0, 0.0),))?;
        let hand = world.spawn_bundle((Transform::from_xyz(2.0, 1.0, 0.0),))?;
        world.insert_resource(Rig { body, hand });
        Ok(())
    }
}

#[test]
fn commands_take_effect_in_their_phase_and_rejections_are_faults() {
    for workers in [1, 3] {
        let seen = Seen::default();
        let mut app = App::builder(AppConfig::default().with_workers(workers))
            .unwrap()
            .module(Game(Arc::clone(&seen)))
            .unwrap()
            .module(TransformModule::default())
            .unwrap()
            .build()
            .unwrap();
        app.start().unwrap();
        let mut cursor = EventCursor::<HierarchyEvent>::default();
        let mut rejected = Vec::new();
        let mut runner_faults = Vec::new();
        for _ in 0..5 {
            app.run_frames_for_test(&mut runner_faults);
            let events = app.world().resource::<Events<HierarchyEvent>>().unwrap();
            rejected.extend(cursor.read(&events).cloned());
        }
        // Frame 0: the hand at its own place; frame 1: attached in `Update`, so `Extract` sees
        // the body's offset in the same frame.
        let seen = seen.lock().unwrap().clone();
        assert_eq!(seen[0], (0, Some(Vec3::new(2.0, 1.0, 0.0)), false));
        assert_eq!(seen[1], (1, Some(Vec3::new(2.0, 11.0, 0.0)), true));
        let rig = *app.world().resource::<Rig>().unwrap();
        assert_eq!(
            rejected,
            [HierarchyEvent::Rejected {
                command: HierarchyCommand::set_parent(rig.body, rig.hand),
                error: HierarchyError::Cycle {
                    child: rig.body,
                    parent: rig.hand
                },
            }]
        );
        // The rejection is one fault of the transform module's `Update` step, in frame 3.
        assert_eq!(runner_faults.len(), 1);
        let (frame, module, unit) = runner_faults[0];
        assert_eq!(frame, 3);
        assert_eq!(
            app.module_names().nth(module).unwrap(),
            TransformModule::NAME
        );
        assert_eq!(unit, FaultUnit::ExclusiveStep(Phase::Update));
    }
}

/// One frame at a time, collecting the faults of each report.
trait OneFrame {
    fn run_frames_for_test(&mut self, faults: &mut Vec<(u64, usize, FaultUnit)>);
}

impl OneFrame for App {
    fn run_frames_for_test(&mut self, faults: &mut Vec<(u64, usize, FaultUnit)>) {
        let mut input = pragma_runtime_test::app::core::FrameInput::new();
        input.now =
            std::time::Duration::from_millis(16 * (self.report().unwrap().totals.frames + 1));
        self.frame(&mut input).unwrap();
        let report = self.report().unwrap();
        for fault in &report.faults {
            faults.push((
                report.frame.get(),
                fault.module.unwrap().index(),
                fault.unit,
            ));
        }
    }
}
