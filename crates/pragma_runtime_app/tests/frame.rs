//! The frame (DECISIONS #11, #13, #28, #33, #34): phase order, exclusive steps after their
//! phase's sync point, the render stage between `Extract` and `Last` without the world, faults
//! attributed to modules without stopping the frame, `FrameInput` applied at the start.
// Test code: a panic is a test failure.
#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use pragma_runtime_app::core::pragma_core::prelude::ThreadPool;
use pragma_runtime_app::core::pragma_ecs::{Commands, EcsError, EventWriter, Res, ResMut, World};
use pragma_runtime_app::core::{
    AppExit, AsyncResult, AsyncResults, BuildCx, ControlEvent, FaultUnit, FixedTime, FrameInput,
    FrameTime, Module, ModuleId, Phase, RenderInput, RenderOutcome, RequestId, RuntimeError,
    TimeConfig,
};
use pragma_runtime_app::{App, AppConfig, HeadlessRunner};

type Log = Arc<Mutex<Vec<String>>>;

fn take(log: &Log) -> Vec<String> {
    std::mem::take(&mut *log.lock().unwrap())
}

/// A module that logs a system and an exclusive step in every phase and a render task.
struct Tracer(Log);

impl Module for Tracer {
    fn name(&self) -> &'static str {
        "tracer"
    }
    fn build(&mut self, cx: &mut BuildCx<'_>) -> Result<(), RuntimeError> {
        for phase in Phase::ALL {
            let log = Arc::clone(&self.0);
            cx.add_system(phase, "system", move || {
                log.lock().unwrap().push(format!("{phase}"));
            })?;
            let log = Arc::clone(&self.0);
            cx.add_exclusive_step(phase, "step", move |_: &mut World, _: &ThreadPool| {
                log.lock().unwrap().push(format!("{phase} step"));
                Ok(())
            })?;
        }
        let log = Arc::clone(&self.0);
        cx.add_render_task("render", move |_: &ThreadPool, _: &mut RenderInput| {
            log.lock().unwrap().push("render".to_owned());
            Ok(RenderOutcome::Presented)
        })?;
        Ok(())
    }
}

fn config() -> AppConfig {
    AppConfig::default()
        .with_workers(2)
        .with_time(TimeConfig::default().with_fixed_dt(Duration::from_millis(10)))
}

#[test]
fn phases_steps_and_the_render_stage_run_in_order() {
    let log = Log::default();
    let mut app = App::builder(config())
        .unwrap()
        .module(Tracer(Arc::clone(&log)))
        .unwrap()
        .build()
        .unwrap();
    app.start().unwrap();
    // 25 ms: two fixed steps.
    app.frame(&mut FrameInput::at(Duration::from_millis(25)))
        .unwrap();
    let expected = [
        "First",
        "First step",
        "PreUpdate",
        "PreUpdate step",
        "FixedUpdate",
        "FixedUpdate step",
        "FixedUpdate",
        "FixedUpdate step",
        "Update",
        "Update step",
        "PostUpdate",
        "PostUpdate step",
        "Extract",
        "Extract step",
        "render",
        "Last",
        "Last step",
    ];
    assert_eq!(take(&log), expected);
    // 4 ms later: no fixed step.
    app.frame(&mut FrameInput::at(Duration::from_millis(29)))
        .unwrap();
    assert!(!take(&log).iter().any(|e| e.starts_with("FixedUpdate")));
    let report = app.report().unwrap();
    assert_eq!(report.frame.get(), 1);
    assert_eq!(report.totals.fixed_steps, 2);
    assert!(report.module("tracer").unwrap().time > Duration::ZERO);
}

#[derive(Default)]
struct DrawList(Vec<u32>);
struct Frame(u32);

/// Extract fills a render buffer; the render task consumes it without the world.
struct Renderer(Arc<Mutex<Vec<Vec<u32>>>>);

impl Module for Renderer {
    fn name(&self) -> &'static str {
        "renderer"
    }
    fn build(&mut self, cx: &mut BuildCx<'_>) -> Result<(), RuntimeError> {
        cx.world().insert_resource(Frame(0));
        cx.add_render_buffer::<DrawList>()?;
        cx.add_system(
            Phase::Extract,
            "extract",
            |mut list: ResMut<DrawList>, mut frame: ResMut<Frame>| {
                assert!(
                    list.0.is_empty(),
                    "the world holds last frame's consumed buffer"
                );
                frame.0 += 1;
                list.0.extend(0..frame.0);
            },
        )?;
        let seen = Arc::clone(&self.0);
        cx.add_render_task("draw", move |_: &ThreadPool, input: &mut RenderInput| {
            let list = input.get_mut::<DrawList>().unwrap();
            seen.lock().unwrap().push(list.0.clone());
            list.0.clear();
            Ok(RenderOutcome::Presented)
        })?;
        Ok(())
    }
}

#[test]
fn render_buffers_reach_the_render_stage_by_swapping() {
    let seen = Arc::default();
    let mut app = App::builder(config())
        .unwrap()
        .module(Renderer(Arc::clone(&seen)))
        .unwrap()
        .build()
        .unwrap();
    app.run(HeadlessRunner::frames(3)).unwrap();
    assert_eq!(*seen.lock().unwrap(), [vec![0], vec![0, 1], vec![0, 1, 2]]);
}

struct Healthy;
struct Faulty;
struct Ticks(u32);

impl Module for Healthy {
    fn name(&self) -> &'static str {
        "healthy"
    }
    fn build(&mut self, cx: &mut BuildCx<'_>) -> Result<(), RuntimeError> {
        cx.world().insert_resource(Ticks(0));
        cx.add_system(Phase::Update, "tick", |mut ticks: ResMut<Ticks>| {
            ticks.0 += 1;
        })?;
        Ok(())
    }
}

impl Module for Faulty {
    fn name(&self) -> &'static str {
        "faulty"
    }
    fn build(&mut self, cx: &mut BuildCx<'_>) -> Result<(), RuntimeError> {
        cx.add_system(Phase::Update, "fails", || -> Result<(), EcsError> {
            Err(EcsError::CapacityExhausted)
        })?;
        cx.add_system(Phase::PostUpdate, "panics", || -> Result<(), EcsError> {
            panic!("system panic")
        })?;
        cx.add_exclusive_step(Phase::Last, "step", |_: &mut World, _: &ThreadPool| {
            panic!("step panic")
        })?;
        cx.add_render_task("draw", |_: &ThreadPool, _: &mut RenderInput| {
            Err(RuntimeError::custom("device lost"))
        })?;
        Ok(())
    }
}

#[test]
fn faults_are_attributed_to_their_module_and_the_frame_continues() {
    let mut app = App::builder(config())
        .unwrap()
        .module(Healthy)
        .unwrap()
        .module(Faulty)
        .unwrap()
        .build()
        .unwrap();
    assert_eq!(
        app.systems().module_of(Phase::Update, "faulty/fails"),
        Some(ModuleId::new(1))
    );
    let summary = app.run(HeadlessRunner::frames(5)).unwrap();
    assert_eq!(summary.frames, 5);
    assert_eq!(summary.faults, 20);
    assert_eq!(app.world().resource::<Ticks>().map(|t| t.0), Some(5));
    let report = app.report().unwrap();
    let units: Vec<FaultUnit> = report.faults.iter().map(|f| f.unit).collect();
    assert_eq!(
        units,
        [
            FaultUnit::System(Phase::Update),
            FaultUnit::System(Phase::PostUpdate),
            FaultUnit::RenderTask,
            FaultUnit::ExclusiveStep(Phase::Last),
        ]
    );
    assert!(
        report
            .faults
            .iter()
            .all(|f| f.module == Some(ModuleId::new(1)))
    );
    assert!(matches!(
        &report.faults[1].error,
        RuntimeError::Ecs(EcsError::SystemPanicked { system, .. }) if system == "faulty/panics"
    ));
    assert!(matches!(
        &report.faults[3].error,
        RuntimeError::Panicked { name, .. } if name == "faulty/step"
    ));
    assert_eq!(report.module("faulty").unwrap().faults_total, 20);
    assert_eq!(report.module("healthy").unwrap().faults_total, 0);
}

struct Ordered;

impl Module for Ordered {
    fn name(&self) -> &'static str {
        "ordered"
    }
    fn build(&mut self, cx: &mut BuildCx<'_>) -> Result<(), RuntimeError> {
        cx.add_system_with(
            Phase::Update,
            "second",
            |mut t: ResMut<Ticks>| {
                assert_eq!(t.0 % 2, 1);
                t.0 += 1;
            },
            |o| o.after("first").after("healthy/tick"),
        )?;
        cx.add_system(Phase::Update, "first", |_: Res<FrameTime>| {})?;
        Ok(())
    }
}

#[test]
fn systems_order_by_local_and_full_names_across_modules() {
    let mut app = App::builder(config())
        .unwrap()
        .module(Healthy)
        .unwrap()
        .module(Ordered)
        .unwrap()
        .build()
        .unwrap();
    let summary = app.run(HeadlessRunner::frames(4)).unwrap();
    assert_eq!(summary.faults, 0);
    assert_eq!(app.world().resource::<Ticks>().map(|t| t.0), Some(8));

    // An order naming an unknown system fails at build with the phase.
    struct Bad;
    impl Module for Bad {
        fn name(&self) -> &'static str {
            "bad"
        }
        fn build(&mut self, cx: &mut BuildCx<'_>) -> Result<(), RuntimeError> {
            cx.add_system_with(Phase::Extract, "x", || {}, |o| o.after("missing"))?;
            Ok(())
        }
    }
    assert!(matches!(
        App::builder(config()).unwrap().module(Bad).unwrap().build(),
        Err(RuntimeError::Schedule {
            phase: Phase::Extract,
            ..
        })
    ));
}

struct Quitter;

impl Module for Quitter {
    fn name(&self) -> &'static str {
        "quitter"
    }
    fn build(&mut self, cx: &mut BuildCx<'_>) -> Result<(), RuntimeError> {
        cx.add_system(
            Phase::Update,
            "quit",
            |time: Res<FrameTime>, mut exit: EventWriter<AppExit>| -> Result<(), EcsError> {
                if time.frame.get() == 6 {
                    exit.send(AppExit)?;
                }
                Ok(())
            },
        )?;
        Ok(())
    }
}

#[test]
fn app_exit_from_a_system_ends_the_run() {
    let mut app = App::builder(config())
        .unwrap()
        .module(Quitter)
        .unwrap()
        .build()
        .unwrap();
    let summary = app.run(HeadlessRunner::until_exit()).unwrap();
    assert_eq!(summary.frames, 7);
    assert!(summary.exit_requested);
}

struct Loads(Arc<Mutex<Vec<(u64, &'static str)>>>);

impl Module for Loads {
    fn name(&self) -> &'static str {
        "loads"
    }
    fn build(&mut self, cx: &mut BuildCx<'_>) -> Result<(), RuntimeError> {
        let seen = Arc::clone(&self.0);
        cx.add_system(
            Phase::First,
            "take",
            move |mut results: ResMut<AsyncResults>| {
                let ids: Vec<RequestId> = results.requests().collect();
                for id in ids.into_iter().filter(|id| id.get() != 99) {
                    let value = results.take::<&'static str>(id).unwrap();
                    seen.lock().unwrap().push((id.get(), value));
                }
            },
        )?;
        Ok(())
    }
}

#[test]
fn async_results_are_applied_by_request_id_and_unclaimed_ones_counted() {
    let seen = Arc::default();
    let mut app = App::builder(config())
        .unwrap()
        .module(Loads(Arc::clone(&seen)))
        .unwrap()
        .build()
        .unwrap();
    app.start().unwrap();
    let mut input = FrameInput::new();
    for (id, value) in [(5, "e"), (99, "nobody"), (2, "b"), (3, "c")] {
        input
            .results
            .push(AsyncResult::new(RequestId::new(id), value));
    }
    app.frame(&mut input).unwrap();
    assert!(input.results.is_empty());
    assert_eq!(*seen.lock().unwrap(), [(2, "b"), (3, "c"), (5, "e")]);
    input.clear();
    app.frame(&mut input).unwrap();
    assert_eq!(app.report().unwrap().unclaimed_results, 1);
}

struct Clocked(Arc<Mutex<Vec<(u64, Duration, u32)>>>);

impl Module for Clocked {
    fn name(&self) -> &'static str {
        "clocked"
    }
    fn build(&mut self, cx: &mut BuildCx<'_>) -> Result<(), RuntimeError> {
        let seen = Arc::clone(&self.0);
        cx.add_system(
            Phase::Update,
            "read",
            move |time: Res<FrameTime>, fixed: Res<FixedTime>| {
                seen.lock()
                    .unwrap()
                    .push((time.frame.get(), time.delta, fixed.steps_this_frame));
            },
        )?;
        cx.add_system(
            Phase::Last,
            "spawn",
            move |mut commands: Commands| -> Result<(), EcsError> {
                commands.spawn()?;
                Ok(())
            },
        )?;
        Ok(())
    }
}

#[test]
fn time_and_control_events_enter_through_frame_input() {
    let seen = Arc::default();
    let mut app = App::builder(config())
        .unwrap()
        .module(Clocked(Arc::clone(&seen)))
        .unwrap()
        .build()
        .unwrap();
    let runner = HeadlessRunner::frames(6)
        .with_fixed_delta(Duration::from_millis(20))
        .with_input(|frame, input| match frame {
            2 => input.control.push(ControlEvent::SetPaused(true)),
            3 => input.control.push(ControlEvent::SetPaused(false)),
            4 => input.control.push(ControlEvent::SetTimeScale(0.5)),
            _ => {}
        });
    app.run(runner).unwrap();
    let ms = Duration::from_millis;
    assert_eq!(
        *seen.lock().unwrap(),
        [
            (0, ms(20), 2),
            (1, ms(20), 2),
            (2, ms(0), 0),
            (3, ms(20), 2),
            (4, ms(10), 1),
            (5, ms(10), 1),
        ]
    );
}
