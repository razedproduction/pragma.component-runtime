//! The runner hook (M6 for the editor slice E1): the runner's events in `FrameInput`, suspend and
//! resume, single steps while paused, the data directory; panics while a module describes itself.
#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use pragma_runtime_app::core::pragma_core::prelude::ThreadPool;
use pragma_runtime_app::core::pragma_ecs::{EventReader, Res};
use pragma_runtime_app::core::{
    BuildCx, Callback, ControlEvent, DataDir, Dependency, FixedTime, FrameInput, FrameTime,
    Lifecycle, Module, Phase, RenderInput, RenderOutcome, RuntimeError, StartCx, StopCx,
    TimeConfig,
};
use pragma_runtime_app::{App, AppConfig, HeadlessRunner, RunSummary, Runner, SuspendPolicy};

const DT: Duration = Duration::from_millis(10);

#[derive(Debug, Clone, PartialEq)]
enum WindowEvent {
    Resized(u32, u32),
    Focused(bool),
}

#[derive(Default)]
struct Seen {
    window: Vec<(u64, WindowEvent)>,
    fixed: u32,
    rendered: u32,
    stopped: bool,
    data_dir: Option<PathBuf>,
}

type Shared = Arc<Mutex<Seen>>;

struct Probe(Shared);

impl Module for Probe {
    fn name(&self) -> &'static str {
        "probe"
    }
    fn build(&mut self, cx: &mut BuildCx<'_>) -> Result<(), RuntimeError> {
        let seen = Arc::clone(&self.0);
        cx.add_system(
            Phase::First,
            "window",
            move |mut events: EventReader<WindowEvent>, time: Res<FrameTime>| {
                let mut seen = seen.lock().unwrap();
                for event in events.read() {
                    seen.window.push((time.frame.get(), event.clone()));
                }
            },
        )?;
        let seen = Arc::clone(&self.0);
        cx.add_system(Phase::FixedUpdate, "count", move |_: Res<FixedTime>| {
            seen.lock().unwrap().fixed += 1;
        })?;
        let seen = Arc::clone(&self.0);
        cx.add_render_task("draw", move |_: &ThreadPool, _: &mut RenderInput| {
            seen.lock().unwrap().rendered += 1;
            Ok(RenderOutcome::Presented)
        })?;
        Ok(())
    }
    fn start(&mut self, cx: &mut StartCx<'_>) -> Result<(), RuntimeError> {
        self.0.lock().unwrap().data_dir = cx
            .world()
            .resource::<DataDir>()
            .map(|d| d.path().to_owned());
        Ok(())
    }
    fn stop(&mut self, _: &mut StopCx<'_>) -> Result<(), RuntimeError> {
        self.0.lock().unwrap().stopped = true;
        Ok(())
    }
}

fn counts(seen: &Shared) -> (u32, u32) {
    let seen = seen.lock().unwrap();
    (seen.fixed, seen.rendered)
}

fn app(seen: &Shared, suspend: SuspendPolicy) -> App {
    let config = AppConfig::default()
        .with_workers(2)
        .with_suspend(suspend)
        .with_time(TimeConfig::default().with_fixed_dt(DT));
    let mut app = App::builder(config)
        .unwrap()
        .module(Probe(Arc::clone(seen)))
        .unwrap()
        .build()
        .unwrap();
    app.start().unwrap();
    app
}

/// Frames of exactly one fixed step each; `script` fills the input of frame `i`.
fn frames(app: &mut App, from: u64, count: u64, mut script: impl FnMut(u64, &mut FrameInput)) {
    let mut input = FrameInput::new();
    for i in from..from + count {
        input.clear();
        input.now = DT * u32::try_from(i + 1).unwrap();
        script(i, &mut input);
        app.frame(&mut input).unwrap();
    }
}

#[test]
fn runner_events_are_read_as_events_in_the_frame_they_enter() {
    let seen = Shared::default();
    let mut app = app(&seen, SuspendPolicy::Pause);
    frames(&mut app, 0, 4, |i, input| {
        if i == 1 {
            input.events.send(WindowEvent::Resized(800, 600)).unwrap();
            input.events.send(WindowEvent::Focused(false)).unwrap();
        }
        if i == 3 {
            input.events.send(WindowEvent::Focused(true)).unwrap();
        }
    });
    assert_eq!(
        seen.lock().unwrap().window,
        [
            (1, WindowEvent::Resized(800, 600)),
            (1, WindowEvent::Focused(false)),
            (3, WindowEvent::Focused(true)),
        ]
    );
    assert_eq!(app.report().unwrap().dropped_events, 0);
}

#[test]
fn suspended_apps_skip_the_render_stage_and_pause_by_default() {
    let seen = Shared::default();
    let mut app = app(&seen, SuspendPolicy::Pause);
    frames(&mut app, 0, 2, |_, _| {});
    assert_eq!(counts(&seen), (2, 2));

    frames(&mut app, 2, 3, |i, input| {
        if i == 2 {
            input.control.push(ControlEvent::Suspend);
        }
    });
    assert_eq!(app.lifecycle(), Lifecycle::Suspended);
    let time = *app.world().resource::<FrameTime>().unwrap();
    assert!(time.suspended && time.paused);
    assert_eq!(time.delta, Duration::ZERO);
    assert_eq!(counts(&seen), (2, 2));

    frames(&mut app, 5, 2, |i, input| {
        if i == 5 {
            input.control.push(ControlEvent::Resume);
        }
    });
    assert_eq!(app.lifecycle(), Lifecycle::Running);
    // Real time kept running while suspended, but no backlog: one step per frame again.
    assert_eq!(counts(&seen), (4, 4));

    // Stopping a suspended app stops its modules.
    frames(&mut app, 7, 1, |_, input| {
        input.control.push(ControlEvent::Suspend)
    });
    app.stop().unwrap();
    assert!(seen.lock().unwrap().stopped);
}

#[test]
fn the_run_policy_keeps_simulating_while_suspended() {
    let seen = Shared::default();
    let mut app = app(&seen, SuspendPolicy::Run);
    frames(&mut app, 0, 4, |i, input| {
        if i == 1 {
            input.control.push(ControlEvent::Suspend);
        }
    });
    assert!(app.is_suspended());
    assert_eq!(counts(&seen), (4, 1));
}

#[test]
fn step_runs_fixed_steps_while_paused_bounded_per_frame() {
    let seen = Shared::default();
    let mut app = app(&seen, SuspendPolicy::Pause);
    frames(&mut app, 0, 1, |_, input| {
        input.control.push(ControlEvent::SetPaused(true))
    });
    assert_eq!(seen.lock().unwrap().fixed, 0);

    // 6 steps with max_steps_per_frame = 4: 4 now, 2 in the next frame.
    frames(&mut app, 1, 1, |_, input| {
        input.control.push(ControlEvent::Step(6))
    });
    let time = *app.world().resource::<FrameTime>().unwrap();
    assert_eq!((time.stepped, time.delta), (4, DT * 4));
    frames(&mut app, 2, 2, |_, _| {});
    assert_eq!(seen.lock().unwrap().fixed, 6);
    assert_eq!(app.world().resource::<FrameTime>().unwrap().stepped, 0);

    // Unpausing drops what is left.
    frames(&mut app, 4, 1, |_, input| {
        input.control.push(ControlEvent::Step(100));
        input.control.push(ControlEvent::SetPaused(false));
    });
    frames(&mut app, 5, 1, |_, input| {
        input.control.push(ControlEvent::SetPaused(true))
    });
    frames(&mut app, 6, 2, |_, _| {});
    // Frame 4 ran its own step (unpaused), frame 5 paused: nothing else.
    assert_eq!(seen.lock().unwrap().fixed, 7);
}

struct Platform;

impl Runner for Platform {
    fn run(self, app: &mut App) -> Result<RunSummary, RuntimeError> {
        HeadlessRunner::frames(1).run(app)
    }
    fn data_dir(&self) -> Option<PathBuf> {
        Some(PathBuf::from("per-user/game"))
    }
}

#[test]
fn the_runner_gives_the_data_directory_before_start() {
    let seen = Shared::default();
    let config = AppConfig::default()
        .with_workers(1)
        .with_data_dir("from-config");
    let mut app = App::builder(config)
        .unwrap()
        .module(Probe(Arc::clone(&seen)))
        .unwrap()
        .build()
        .unwrap();
    app.run(Platform).unwrap();
    assert_eq!(
        seen.lock().unwrap().data_dir.as_deref(),
        Some(Path::new("per-user/game"))
    );

    let config = AppConfig::default()
        .with_workers(1)
        .with_data_dir("from-config");
    let mut app = App::builder(config).unwrap().build().unwrap();
    app.run(HeadlessRunner::frames(1)).unwrap();
    assert_eq!(app.data_dir(), Path::new("from-config"));
}

/// Panics while a module describes itself are the module's faults (fault injection).
struct Faulty {
    name_panics: bool,
}

impl Module for Faulty {
    fn name(&self) -> &'static str {
        assert!(!self.name_panics, "no name");
        "faulty"
    }
    fn dependencies(&self) -> &[Dependency] {
        panic!("no dependencies")
    }
    fn build(&mut self, _: &mut BuildCx<'_>) -> Result<(), RuntimeError> {
        Ok(())
    }
}

#[test]
fn panics_while_describing_a_module_are_typed_errors() {
    let builder = || App::builder(AppConfig::default().with_workers(1)).unwrap();
    let error = builder()
        .module(Faulty { name_panics: true })
        .unwrap()
        .build()
        .unwrap_err();
    assert!(matches!(
        error,
        RuntimeError::ModulePanicked { module: "<unnamed>", callback: Callback::Describe, ref message }
            if message == "no name"
    ));
    let error = builder()
        .module(Faulty { name_panics: false })
        .unwrap()
        .build()
        .unwrap_err();
    assert!(matches!(
        error,
        RuntimeError::ModulePanicked { module: "faulty", callback: Callback::Describe, ref message }
            if message == "no dependencies"
    ));
}
