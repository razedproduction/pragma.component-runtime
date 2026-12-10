//! The lifecycle (DECISIONS #10, #40): build, start and stop order, an essential module's failed
//! start stops the started ones in reverse, an optional one is left out, panics in callbacks
//! are caught.
// Test code: a panic is a test failure.
#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]

use std::sync::{Arc, Mutex};

use pragma_runtime_app::core::pragma_core::prelude::ThreadPool;
use pragma_runtime_app::core::pragma_ecs::World;
use pragma_runtime_app::core::{
    BuildCx, Callback, Criticality, Dependency, FaultUnit, FrameInput, Lifecycle, Module,
    ModuleState, Phase, RenderInput, RenderOutcome, RuntimeError, StartCx, StopCx,
};
use pragma_runtime_app::{App, AppConfig, HeadlessRunner};

type Log = Arc<Mutex<Vec<String>>>;

#[derive(Clone, Copy, PartialEq)]
enum Fail {
    No,
    Error,
    Panic,
}

struct Probe {
    name: &'static str,
    deps: &'static [Dependency],
    criticality: Criticality,
    build: Fail,
    start: Fail,
    stop: Fail,
    log: Log,
}

impl Probe {
    fn new(name: &'static str, log: &Log) -> Self {
        Self {
            name,
            deps: &[],
            criticality: Criticality::Essential,
            build: Fail::No,
            start: Fail::No,
            stop: Fail::No,
            log: Arc::clone(log),
        }
    }
}

fn act(log: &Log, what: String, fail: Fail) -> Result<(), RuntimeError> {
    log.lock().unwrap().push(what.clone());
    match fail {
        Fail::No => Ok(()),
        Fail::Error => Err(RuntimeError::custom(format!("{what} failed"))),
        Fail::Panic => panic!("{what} panicked"),
    }
}

impl Module for Probe {
    fn name(&self) -> &'static str {
        self.name
    }
    fn dependencies(&self) -> &[Dependency] {
        self.deps
    }
    fn criticality(&self) -> Criticality {
        self.criticality
    }
    fn build(&mut self, cx: &mut BuildCx<'_>) -> Result<(), RuntimeError> {
        let log = Arc::clone(&self.log);
        cx.add_exclusive_step(
            Phase::Update,
            "step",
            move |_: &mut World, _: &ThreadPool| {
                log.lock().unwrap().push("step".to_owned());
                Ok(())
            },
        )?;
        let log = Arc::clone(&self.log);
        cx.add_render_task("draw", move |_: &ThreadPool, _: &mut RenderInput| {
            log.lock().unwrap().push("draw".to_owned());
            Ok(RenderOutcome::Presented)
        })?;
        act(&self.log, format!("build {}", self.name), self.build)
    }
    fn start(&mut self, _: &mut StartCx<'_>) -> Result<(), RuntimeError> {
        act(&self.log, format!("start {}", self.name), self.start)
    }
    fn stop(&mut self, _: &mut StopCx<'_>) -> Result<(), RuntimeError> {
        act(&self.log, format!("stop {}", self.name), self.stop)
    }
}

fn app(modules: Vec<Probe>) -> Result<App, RuntimeError> {
    let mut builder = App::builder(AppConfig::default().with_workers(1))?;
    for module in modules {
        builder.add_module(module)?;
    }
    builder.build()
}

fn take(log: &Log) -> Vec<String> {
    std::mem::take(&mut *log.lock().unwrap())
}

#[test]
fn modules_build_and_start_in_graph_order_and_stop_in_reverse() {
    const NEEDS_B: &[Dependency] = &[Dependency::required("b")];
    let log = Log::default();
    let mut a = Probe::new("a", &log);
    a.deps = NEEDS_B;
    let mut app = app(vec![a, Probe::new("b", &log), Probe::new("c", &log)]).unwrap();
    assert_eq!(take(&log), ["build b", "build a", "build c"]);
    app.start().unwrap();
    assert_eq!(take(&log), ["start b", "start a", "start c"]);
    assert_eq!(app.module_state("a"), Some(ModuleState::Running));
    app.stop().unwrap();
    assert_eq!(take(&log), ["stop c", "stop a", "stop b"]);
    assert_eq!(app.module_state("a"), Some(ModuleState::Stopped));
}

#[test]
fn an_essential_start_failure_stops_the_started_modules_in_reverse() {
    for fail in [Fail::Error, Fail::Panic] {
        let log = Log::default();
        let mut b = Probe::new("b", &log);
        b.start = fail;
        let mut app = app(vec![Probe::new("a", &log), b, Probe::new("c", &log)]).unwrap();
        take(&log);
        let error = app.start().unwrap_err();
        match (fail, &error) {
            (
                Fail::Error,
                RuntimeError::ModuleFailed {
                    module: "b",
                    callback: Callback::Start,
                    ..
                },
            )
            | (
                Fail::Panic,
                RuntimeError::ModulePanicked {
                    module: "b",
                    callback: Callback::Start,
                    ..
                },
            ) => {}
            _ => panic!("unexpected {error:?}"),
        }
        // `c` never started, `b` failed, `a` is stopped.
        assert_eq!(take(&log), ["start a", "start b", "stop a"]);
        assert_eq!(app.lifecycle(), Lifecycle::Stopped);
        assert!(matches!(
            app.frame(&mut FrameInput::new()),
            Err(RuntimeError::InvalidState { .. })
        ));
        drop(app);
        assert!(take(&log).is_empty(), "nothing is stopped twice");
    }
}

#[test]
fn an_optional_start_failure_leaves_the_module_out() {
    let log = Log::default();
    let mut b = Probe::new("b", &log);
    b.start = Fail::Error;
    b.criticality = Criticality::Optional;
    let mut app = app(vec![Probe::new("a", &log), b]).unwrap();
    take(&log);
    app.start().unwrap();
    assert_eq!(app.module_state("b"), Some(ModuleState::Failed));
    assert_eq!(app.lifecycle_faults().len(), 1);
    assert_eq!(
        app.lifecycle_faults()[0].unit,
        FaultUnit::Callback(Callback::Start)
    );
    take(&log);

    // Its exclusive step and render task are skipped; `a`'s run.
    app.frame(&mut FrameInput::new()).unwrap();
    assert_eq!(take(&log), ["step", "draw"]);
    let report = app.report().unwrap();
    assert_eq!(
        report.faults.len(),
        1,
        "the first report opens with the start fault"
    );
    assert_eq!(report.module("b").unwrap().state, ModuleState::Failed);
    drop(report);
    app.frame(&mut FrameInput::new()).unwrap();
    assert!(app.report().unwrap().faults.is_empty());
    take(&log);

    app.stop().unwrap();
    assert_eq!(
        take(&log),
        ["stop a"],
        "a module that did not start is not stopped"
    );
}

#[test]
fn panics_in_build_and_stop_are_caught() {
    let log = Log::default();
    let mut a = Probe::new("a", &log);
    a.build = Fail::Panic;
    assert!(matches!(
        app(vec![a]),
        Err(RuntimeError::ModulePanicked {
            module: "a",
            callback: Callback::Build,
            ..
        })
    ));

    let mut a = Probe::new("a", &log);
    a.stop = Fail::Panic;
    let mut b = Probe::new("b", &log);
    b.stop = Fail::Error;
    let mut app = app(vec![a, b, Probe::new("c", &log)]).unwrap();
    app.start().unwrap();
    take(&log);
    let error = app.stop().unwrap_err();
    assert!(matches!(
        error,
        RuntimeError::ModuleFailed { module: "b", .. }
    ));
    // Every stop ran, in reverse, despite the failures.
    assert_eq!(take(&log), ["stop c", "stop b", "stop a"]);
    assert_eq!(app.lifecycle_faults().len(), 2);
}

#[test]
fn lifecycle_misuse_is_a_typed_error() {
    let log = Log::default();
    let mut app = app(vec![Probe::new("a", &log)]).unwrap();
    assert!(matches!(
        app.frame(&mut FrameInput::new()),
        Err(RuntimeError::InvalidState {
            operation: "frame",
            state: Lifecycle::Built
        })
    ));
    app.start().unwrap();
    assert!(matches!(
        app.start(),
        Err(RuntimeError::InvalidState {
            operation: "start",
            state: Lifecycle::Running
        })
    ));
}

#[test]
fn dropping_a_running_app_stops_it_and_run_stops_too() {
    let log = Log::default();
    let mut first = app(vec![Probe::new("a", &log), Probe::new("b", &log)]).unwrap();
    first.start().unwrap();
    take(&log);
    drop(first);
    assert_eq!(take(&log), ["stop b", "stop a"]);

    let mut app = app(vec![Probe::new("a", &log)]).unwrap();
    let summary = app.run(HeadlessRunner::frames(3)).unwrap();
    assert_eq!(summary.frames, 3);
    let log = take(&log);
    assert_eq!(log.first().map(String::as_str), Some("build a"));
    assert_eq!(log.last().map(String::as_str), Some("stop a"));
    assert_eq!(app.lifecycle(), Lifecycle::Stopped);
}

/// The app can be moved to the thread that runs it (a runner, a server's loop).
#[test]
fn the_app_is_send() {
    fn assert_send<T: Send>() {}
    assert_send::<App>();
    assert_send::<pragma_runtime_app::AppBuilder>();
}
