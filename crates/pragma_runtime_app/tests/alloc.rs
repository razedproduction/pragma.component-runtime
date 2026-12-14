//! A warm frame allocates nothing (`docs/performance.md`, roadmap M1): a counting global
//! allocator over a window of warm frames of an app with systems in every phase, events,
//! resources, exclusive steps, render buffers and a render task, with 0..k fixed steps per frame
//! and a reused `FrameInput`.
//!
//! A separate test binary with a counting global allocator (DECISIONS #42, as pragma_ecs
//! `tests/oom.rs`): the only `unsafe` in the repository, in test code that never reaches the
//! library.
// Test code: a panic is a test failure.
#![allow(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    clippy::cast_precision_loss
)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use pragma_runtime_app::core::pragma_core::prelude::ThreadPool;
use pragma_runtime_app::core::pragma_ecs::{
    EcsError, Entity, EventReader, EventWriter, Res, ResMut, View, World,
};
use pragma_runtime_app::core::{
    BuildCx, ControlEvent, FixedTime, FrameInput, FrameTime, Module, Phase, RenderInput,
    RenderOutcome, RuntimeError, TimeConfig,
};
use pragma_runtime_app::{App, AppConfig};
use pragma_runtime_transform::{
    HierarchyCommand, Transform, TransformModule, TransformReport, set_parent,
};

/// The system allocator, counting allocations (on every thread) while `COUNTING` is raised.
struct Counting;

static COUNTING: AtomicBool = AtomicBool::new(false);
static ALLOCATIONS: AtomicUsize = AtomicUsize::new(0);

fn count() {
    if COUNTING.load(Ordering::Relaxed) {
        ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
    }
}

// SAFETY: every method delegates to `System` with the same arguments; counting touches only
// atomics and never allocates.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count();
        // SAFETY: the `alloc` contract is passed through from the caller unchanged.
        unsafe { System.alloc(layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        count();
        // SAFETY: `ptr` was allocated by `System` through this allocator; the contract is passed
        // through as is.
        unsafe { System.realloc(ptr, layout, new_size) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: `ptr` was allocated by `System` through this allocator.
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

struct Position(f32);
struct Velocity(f32);
struct Hit(u32);
struct Score(u64);
#[derive(Default)]
struct Sprites(Vec<f32>);

/// A runner's event, sent every frame.
struct Cursor(f32);

/// Moves a tenth of the hierarchy every frame and moves one child between two parents.
struct Mover;

impl Module for Mover {
    fn name(&self) -> &'static str {
        "mover"
    }
    fn build(&mut self, cx: &mut BuildCx<'_>) -> Result<(), RuntimeError> {
        cx.add_system(
            Phase::Update,
            "move",
            |mut nodes: View<&mut Transform>,
             time: Res<FrameTime>,
             mut cursor: EventReader<Cursor>,
             mut hierarchy: EventWriter<HierarchyCommand>,
             rig: Res<Rig>|
             -> Result<(), EcsError> {
                let shift = cursor.read().map(|c| c.0).sum::<f32>();
                let frame = time.frame.get();
                for (i, mut node) in nodes.iter_mut()?.enumerate() {
                    if (i as u64 + frame).is_multiple_of(10) {
                        node.translation.x += shift;
                    }
                }
                let parent = if frame.is_multiple_of(2) {
                    rig.a
                } else {
                    rig.b
                };
                hierarchy.send(HierarchyCommand::set_parent(rig.child, parent))?;
                Ok(())
            },
        )?;
        Ok(())
    }
}

struct Rig {
    a: Entity,
    b: Entity,
    child: Entity,
}

/// A module that uses everything a frame offers.
struct Busy;

impl Module for Busy {
    fn name(&self) -> &'static str {
        "busy"
    }
    fn build(&mut self, cx: &mut BuildCx<'_>) -> Result<(), RuntimeError> {
        cx.world().insert_resource(Score(0));
        cx.add_render_buffer::<Sprites>()?;
        for phase in Phase::ALL {
            cx.add_system(phase, "noop", || {})?;
        }
        cx.add_system(
            Phase::FixedUpdate,
            "integrate",
            |mut bodies: View<(&mut Position, &Velocity)>,
             fixed: Res<FixedTime>,
             mut hits: EventWriter<Hit>|
             -> Result<(), EcsError> {
                for (mut position, velocity) in bodies.iter_mut()? {
                    position.0 += velocity.0 * fixed.dt_secs();
                    if position.0 > 100.0 {
                        position.0 -= 100.0;
                        hits.send(Hit(1))?;
                    }
                }
                Ok(())
            },
        )?;
        cx.add_system(
            Phase::Update,
            "score",
            |mut hits: EventReader<Hit>, mut score: ResMut<Score>, _: Res<FrameTime>| {
                score.0 += hits.read().map(|h| u64::from(h.0)).sum::<u64>();
            },
        )?;
        cx.add_system(
            Phase::Extract,
            "extract",
            |mut bodies: View<&Position>, mut sprites: ResMut<Sprites>| -> Result<(), EcsError> {
                sprites.0.clear();
                sprites.0.extend(bodies.iter()?.map(|p| p.0));
                Ok(())
            },
        )?;
        cx.add_exclusive_step(
            Phase::PostUpdate,
            "check",
            |world: &mut World, _: &ThreadPool| {
                if let Some(score) = world.resource_mut::<Score>() {
                    score.0 = score.0.wrapping_add(1);
                }
                Ok(())
            },
        )?;
        let mut drawn = 0_usize;
        cx.add_render_task("draw", move |_: &ThreadPool, input: &mut RenderInput| {
            if let Some(sprites) = input.get_mut::<Sprites>() {
                drawn = drawn.wrapping_add(sprites.0.len());
                sprites.0.clear();
            }
            Ok(RenderOutcome::Presented)
        })?;
        Ok(())
    }
}

fn frames(app: &mut App, input: &mut FrameInput, now: &mut Duration, count: u64) {
    for frame in 0..count {
        input.clear();
        // 0..4 fixed steps per frame, a pause now and then.
        *now += Duration::from_millis((frame * 7) % 45);
        input.now = *now;
        if frame % 50 == 10 {
            input.control.push(ControlEvent::SetPaused(true));
        }
        if frame % 50 == 11 {
            input.control.push(ControlEvent::Step(2));
        }
        if frame % 50 == 12 {
            input.control.push(ControlEvent::SetPaused(false));
        }
        if frame % 50 == 20 {
            input.control.push(ControlEvent::Suspend);
        }
        if frame % 50 == 23 {
            input.control.push(ControlEvent::Resume);
        }
        input.events.send(Cursor(0.5)).unwrap();
        app.frame(input).unwrap();
    }
}

#[test]
fn a_warm_frame_allocates_nothing() {
    // The counter counts (so a zero below means something).
    ALLOCATIONS.store(0, Ordering::SeqCst);
    COUNTING.store(true, Ordering::SeqCst);
    let probe = std::hint::black_box(vec![1_u8; 16]);
    COUNTING.store(false, Ordering::SeqCst);
    drop(probe);
    assert_eq!(ALLOCATIONS.load(Ordering::SeqCst), 1);

    for workers in [1, 4] {
        let config = AppConfig::default().with_workers(workers).with_time(
            TimeConfig::default()
                .with_fixed_dt(Duration::from_millis(10))
                .with_max_steps_per_frame(4),
        );
        let mut app = App::builder(config)
            .unwrap()
            .module(Busy)
            .unwrap()
            .module(TransformModule::default())
            .unwrap()
            .module(Mover)
            .unwrap()
            .build()
            .unwrap();
        for i in 0..1000 {
            app.world_mut()
                .spawn_bundle((Position(i as f32 / 10.0), Velocity(50.0)))
                .unwrap();
        }
        // A hierarchy: 100 parents of 9 children each, and a child that changes parents.
        let world = app.world_mut();
        let mut parents = Vec::new();
        for p in 0..100 {
            let parent = world
                .spawn_bundle((Transform::from_xyz(p as f32, 0.0, 0.0),))
                .unwrap();
            parents.push(parent);
            for c in 0..9 {
                let child = world
                    .spawn_bundle((Transform::from_xyz(0.0, c as f32, 0.0),))
                    .unwrap();
                set_parent(world, child, parent).unwrap();
            }
        }
        let child = world.spawn_bundle((Transform::IDENTITY,)).unwrap();
        world.insert_resource(Rig {
            a: parents[0],
            b: parents[1],
            child,
        });
        app.start().unwrap();
        let mut input = FrameInput::new();
        input.control.reserve(4);
        let mut now = Duration::ZERO;
        // Warm up: buffers reach their steady capacity.
        frames(&mut app, &mut input, &mut now, 200);

        ALLOCATIONS.store(0, Ordering::SeqCst);
        COUNTING.store(true, Ordering::SeqCst);
        frames(&mut app, &mut input, &mut now, 500);
        COUNTING.store(false, Ordering::SeqCst);
        let allocations = ALLOCATIONS.load(Ordering::SeqCst);

        let report = app.report().unwrap();
        assert_eq!(report.totals.faults, 0, "{:?}", report.faults);
        assert!(report.totals.fixed_steps > 500, "the fixed step ran");
        drop(report);
        assert!(app.world().resource::<Score>().unwrap().0 > 700);
        let propagated = *app.world().resource::<TransformReport>().unwrap();
        assert!(propagated.recomputed > 0, "the hierarchy was propagated");
        assert_eq!(
            allocations, 0,
            "{allocations} allocations in 500 warm frames on {workers} workers"
        );
    }
}
