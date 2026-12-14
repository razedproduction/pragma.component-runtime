//! The lifecycle (DECISIONS #10) and the frame loop (DECISIONS #11–#13, #33, #34).

use std::mem;
use std::panic::{self, AssertUnwindSafe};
use std::time::{Duration, Instant};

use crate::app::{App, ModuleSlot};
use crate::config::SuspendPolicy;
use crate::core::pragma_core::base::Tick;
use crate::core::pragma_core::jobs::ThreadPool;
use crate::core::pragma_ecs::{EcsError, Events, World};
use crate::core::{
    AppExit, AsyncResults, Callback, ControlEvent, Criticality, DataDir, FaultRecord, FaultUnit,
    FixedTime, FrameInput, FrameTime, Lifecycle, ModuleId, ModuleState, Phase, RuntimeError,
    RuntimeReport, StartCx, StepEntry, StopCx, SystemTable, TimeControl, call_module,
    panic_message,
};
use crate::runner::{RunSummary, Runner};

/// The module id of the slot at `index`; ids are checked to fit at build.
fn module_id(index: usize) -> ModuleId {
    ModuleId::new(u32::try_from(index).unwrap_or(u32::MAX))
}

fn is_running(modules: &[ModuleSlot], module: ModuleId) -> bool {
    modules
        .get(module.index())
        .is_some_and(|m| m.state.is_running())
}

fn add_module_time(report: &mut RuntimeReport, module: ModuleId, time: Duration) {
    if let Some(line) = report.modules.get_mut(module.index()) {
        line.time = line.time.saturating_add(time);
    }
}

/// The system an ECS error names, if any.
fn failed_system(error: &EcsError) -> Option<&str> {
    match error {
        EcsError::SystemFailed { system, .. }
        | EcsError::SystemPanicked { system, .. }
        | EcsError::MissingResource { system, .. }
        | EcsError::CommandFailed { system, .. } => Some(system.as_str()),
        _ => None,
    }
}

/// Runs one phase: its schedule (skipped when empty), then its exclusive steps in registration
/// order. Every failure becomes a fault record of the module it belongs to; nothing here returns
/// an error (fault-tolerance RT1, RT2).
#[allow(clippy::too_many_arguments)]
fn run_phase(
    phase: Phase,
    schedule: &mut crate::core::pragma_ecs::Schedule,
    steps: &mut [StepEntry],
    world: &mut World,
    pool: &ThreadPool,
    modules: &[ModuleSlot],
    systems: &SystemTable,
    report: &mut RuntimeReport,
) {
    let started = Instant::now();
    let frame = report.frame;
    if !schedule.is_empty()
        && let Err(error) = schedule.run(world, pool)
    {
        let module = failed_system(&error).and_then(|system| systems.module_of(phase, system));
        let unit = if module.is_some() {
            FaultUnit::System(phase)
        } else {
            FaultUnit::Phase(phase)
        };
        report.record(FaultRecord::new(
            module,
            unit,
            frame,
            RuntimeError::Ecs(error),
        ));
    }
    for entry in steps.iter_mut() {
        if !is_running(modules, entry.module) {
            continue;
        }
        let step_started = Instant::now();
        let step = &mut entry.step;
        let outcome = panic::catch_unwind(AssertUnwindSafe(|| step.run(world, pool)));
        let error = match outcome {
            Ok(Ok(())) => None,
            Ok(Err(error)) => Some(error),
            Err(payload) => Some(RuntimeError::Panicked {
                name: entry.name.clone(),
                message: panic_message(payload.as_ref()),
            }),
        };
        if let Some(error) = error {
            report.record(FaultRecord::new(
                Some(entry.module),
                FaultUnit::ExclusiveStep(phase),
                frame,
                error,
            ));
        }
        add_module_time(report, entry.module, step_started.elapsed());
    }
    let time = report.phases.get_mut(phase);
    *time = time.saturating_add(started.elapsed());
}

impl App {
    /// Starts the modules in module order (DECISIONS #10): devices, files, initial state.
    ///
    /// An essential module whose `start` fails or panics stops the modules already started, in
    /// reverse order, and its error is returned; the app is then stopped. An optional module
    /// whose `start` fails is left out ([`ModuleState::Failed`], DECISIONS #40): the fault is in
    /// [`lifecycle_faults`](Self::lifecycle_faults) and the first frame's report, and the app
    /// runs without it.
    ///
    /// ```
    /// use pragma_runtime_app::{App, AppConfig};
    /// use pragma_runtime_app::core::{BuildCx, Lifecycle, Module, RuntimeError, StartCx};
    ///
    /// struct Device;
    /// impl Module for Device {
    ///     fn name(&self) -> &'static str { "device" }
    ///     fn build(&mut self, _: &mut BuildCx<'_>) -> Result<(), RuntimeError> { Ok(()) }
    ///     fn start(&mut self, _: &mut StartCx<'_>) -> Result<(), RuntimeError> {
    ///         Err(RuntimeError::custom("no device"))
    ///     }
    /// }
    ///
    /// let mut app = App::builder(AppConfig::default().with_workers(1))?.module(Device)?.build()?;
    /// assert!(matches!(app.start(), Err(RuntimeError::ModuleFailed { module: "device", .. })));
    /// assert_eq!(app.lifecycle(), Lifecycle::Stopped);
    /// # Ok::<(), RuntimeError>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`RuntimeError::InvalidState`] unless the app is built and not started;
    /// [`RuntimeError::ModuleFailed`] / [`RuntimeError::ModulePanicked`] of an essential module.
    pub fn start(&mut self) -> Result<(), RuntimeError> {
        if self.lifecycle != Lifecycle::Built {
            return Err(RuntimeError::InvalidState {
                operation: "start",
                state: self.lifecycle,
            });
        }
        let dir = DataDir::new(self.config.data_dir());
        match self.world.resource_mut::<DataDir>() {
            Some(stored) => *stored = dir,
            None => {
                self.world.insert_resource(dir);
            }
        }
        for index in 0..self.modules.len() {
            let id = module_id(index);
            let Some(slot) = self.modules.get_mut(index) else {
                continue;
            };
            let name = slot.name;
            let module = &mut slot.module;
            let (world, pool, executor) = (&mut self.world, &self.pool, &self.executor);
            let started = call_module(name, Callback::Start, || {
                module.start(&mut StartCx::new(id, name, world, pool, executor))
            });
            match started {
                Ok(()) => slot.state = ModuleState::Running,
                Err(error) if slot.criticality == Criticality::Optional => {
                    slot.state = ModuleState::Failed;
                    self.lifecycle_fault(id, Callback::Start, error);
                }
                Err(error) => {
                    // Their failures are kept in `lifecycle_faults`; the start error is returned.
                    let _ = self.stop_modules();
                    self.lifecycle = Lifecycle::Stopped;
                    return Err(error);
                }
            }
        }
        self.report_start_faults = !self.lifecycle_faults.is_empty();
        self.lifecycle = Lifecycle::Running;
        Ok(())
    }

    /// Stops every started module in reverse module order (DECISIONS #10, #32); every `stop` is
    /// called even if an earlier one fails or panics. Stopping a stopped app does nothing; an app
    /// that was built but never started just becomes stopped.
    ///
    /// ```
    /// use pragma_runtime_app::{App, AppConfig};
    /// use pragma_runtime_app::core::Lifecycle;
    ///
    /// let mut app = App::builder(AppConfig::default().with_workers(1))?.build()?;
    /// app.start()?;
    /// app.stop()?;
    /// assert_eq!(app.lifecycle(), Lifecycle::Stopped);
    /// app.stop()?; // idempotent
    /// # Ok::<(), pragma_runtime_app::core::RuntimeError>(())
    /// ```
    ///
    /// # Errors
    ///
    /// The first error or panic of a module's `stop` (the others are in
    /// [`lifecycle_faults`](Self::lifecycle_faults)).
    pub fn stop(&mut self) -> Result<(), RuntimeError> {
        let result = match self.lifecycle {
            Lifecycle::Running | Lifecycle::Suspended => self.stop_modules(),
            _ => Ok(()),
        };
        self.lifecycle = Lifecycle::Stopped;
        result
    }

    /// Stops the running modules in reverse order; returns the first failure.
    fn stop_modules(&mut self) -> Result<(), RuntimeError> {
        let mut first = Ok(());
        for index in (0..self.modules.len()).rev() {
            let id = module_id(index);
            let Some(slot) = self.modules.get_mut(index) else {
                continue;
            };
            if !slot.state.is_running() {
                continue;
            }
            let name = slot.name;
            let module = &mut slot.module;
            let (world, pool, executor) = (&mut self.world, &self.pool, &self.executor);
            let stopped = call_module(name, Callback::Stop, || {
                module.stop(&mut StopCx::new(id, name, world, pool, executor))
            });
            slot.state = ModuleState::Stopped;
            if let Err(error) = stopped {
                if first.is_ok() {
                    first = Err(error.clone());
                }
                self.lifecycle_fault(id, Callback::Stop, error);
            }
        }
        first
    }

    fn lifecycle_fault(&mut self, module: ModuleId, callback: Callback, error: RuntimeError) {
        if self.lifecycle_faults.try_reserve(1).is_ok() {
            self.lifecycle_faults.push(FaultRecord::new(
                Some(module),
                FaultUnit::Callback(callback),
                self.frame,
                error,
            ));
        }
    }

    /// Runs one frame (`docs/architecture.md` §5): applies `input` (control events, time, async
    /// results), runs `First`, `PreUpdate`, `FixedUpdate` 0..k times, `Update`, `PostUpdate`,
    /// `Extract` — each phase's schedule followed by its exclusive steps — then the render
    /// stage, then `Last`, then updates every event type once (DECISIONS #34) and writes the
    /// [`RuntimeReport`].
    ///
    /// A system, exclusive step or render task that fails or panics is a fault recorded in the
    /// report, attributed to its module; the frame continues. The input's control events and
    /// results are taken out (the vectors keep their capacity), so a runner refills the same
    /// `FrameInput` every frame and a warm frame allocates nothing.
    ///
    /// ```
    /// use std::time::Duration;
    /// use pragma_runtime_app::{App, AppConfig};
    /// use pragma_runtime_app::core::pragma_ecs::{EcsError, Res, ResMut};
    /// use pragma_runtime_app::core::{BuildCx, FixedTime, FrameInput, Module, Phase, RuntimeError, TimeConfig};
    ///
    /// struct Steps(u32);
    /// struct Counter;
    /// impl Module for Counter {
    ///     fn name(&self) -> &'static str { "counter" }
    ///     fn build(&mut self, cx: &mut BuildCx<'_>) -> Result<(), RuntimeError> {
    ///         cx.world().insert_resource(Steps(0));
    ///         cx.add_system(Phase::FixedUpdate, "count", |mut s: ResMut<Steps>, _: Res<FixedTime>| -> Result<(), EcsError> {
    ///             s.0 += 1;
    ///             Ok(())
    ///         })?;
    ///         Ok(())
    ///     }
    /// }
    ///
    /// let time = TimeConfig::default().with_fixed_dt(Duration::from_millis(10));
    /// let config = AppConfig::default().with_workers(1).with_time(time);
    /// let mut app = App::builder(config)?.module(Counter)?.build()?;
    /// app.start()?;
    /// let mut input = FrameInput::new();
    /// for frame in 1..=6_u64 {
    ///     input.clear();
    ///     input.now = Duration::from_millis(25 * frame); // 25 ms frames, 10 ms fixed step
    ///     app.frame(&mut input)?;
    /// }
    /// // 150 ms of game time: 15 fixed steps.
    /// assert_eq!(app.world().resource::<Steps>().map(|s| s.0), Some(15));
    /// # Ok::<(), RuntimeError>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`RuntimeError::InvalidState`] unless the app is running. Faults inside the frame are not
    /// errors: they are in the report.
    pub fn frame(&mut self, input: &mut FrameInput) -> Result<(), RuntimeError> {
        if !matches!(self.lifecycle, Lifecycle::Running | Lifecycle::Suspended) {
            return Err(RuntimeError::InvalidState {
                operation: "frame",
                state: self.lifecycle,
            });
        }
        let frame_started = Instant::now();
        let frame = self.frame;
        self.report.begin_frame(frame);
        self.report.totals = self.totals;
        for (line, (slot, total)) in self
            .report
            .modules
            .iter_mut()
            .zip(self.modules.iter().zip(&self.module_faults))
        {
            line.state = slot.state;
            line.faults_total = *total;
        }
        if mem::take(&mut self.report_start_faults) {
            for fault in self
                .lifecycle_faults
                .iter()
                .filter(|f| f.unit == FaultUnit::Callback(Callback::Start))
            {
                self.report.record(fault.clone());
            }
        }

        // 1. Apply the input: control events, time, async results.
        let mut control = self
            .world
            .resource::<TimeControl>()
            .map(|c| *c)
            .unwrap_or_default();
        for event in input.control.drain(..) {
            match event {
                ControlEvent::Exit => self.exit_requested = true,
                ControlEvent::SetTimeScale(scale) => control.scale = scale,
                ControlEvent::SetPaused(paused) => control.paused = paused,
                ControlEvent::Step(steps) => {
                    self.pending_steps = self.pending_steps.saturating_add(steps);
                }
                ControlEvent::Suspend => self.lifecycle = Lifecycle::Suspended,
                ControlEvent::Resume => self.lifecycle = Lifecycle::Running,
                // The supervisor's decisions join in M2, with their handling here.
                _ => {}
            }
        }
        match self.world.resource_mut::<TimeControl>() {
            Some(stored) => *stored = control,
            None => {
                self.world.insert_resource(control);
            }
        }
        let dropped_events = input.events.deliver(&mut self.world);
        self.report.dropped_events = u32::try_from(dropped_events).unwrap_or(u32::MAX);
        let suspended = self.lifecycle == Lifecycle::Suspended;
        let mut effective = control;
        if suspended && self.config.suspend() == SuspendPolicy::Pause {
            effective.paused = true;
        }
        let real_delta = input.now.saturating_sub(self.last_now);
        self.last_now = self.last_now.max(input.now);
        let mut plan = self.fixed.advance(real_delta, effective);
        // Single steps while paused (ControlEvent::Step), bounded per frame.
        let mut stepped = 0_u32;
        if effective.paused {
            stepped = self
                .pending_steps
                .min(self.fixed.config().max_steps_per_frame());
            self.pending_steps = self.pending_steps.saturating_sub(stepped);
            plan.steps = plan.steps.saturating_add(stepped);
            plan.delta = self.fixed.config().fixed_dt().saturating_mul(stepped);
        } else {
            self.pending_steps = 0;
        }
        self.elapsed = self.elapsed.saturating_add(plan.delta);
        let frame_time = {
            let mut time = FrameTime::default();
            time.frame = frame;
            time.real_delta = real_delta;
            time.delta = plan.delta;
            time.elapsed = self.elapsed;
            time.scale = control.effective_scale();
            time.paused = effective.paused;
            time.suspended = suspended;
            time.stepped = stepped;
            time.clamped = plan.clamped;
            time
        };
        match self.world.resource_mut::<FrameTime>() {
            Some(stored) => *stored = frame_time,
            None => {
                self.world.insert_resource(frame_time);
            }
        }
        let dt = self.fixed.config().fixed_dt();
        let mut fixed = self
            .world
            .resource::<FixedTime>()
            .map(|f| *f)
            .unwrap_or_else(|| FixedTime::new(dt));
        fixed.dt = dt;
        fixed.steps_this_frame = plan.steps;
        let unclaimed = match self.world.resource_mut::<AsyncResults>() {
            Some(results) => results.receive(&mut input.results),
            None => 0,
        };
        input.results.clear();
        self.report.unclaimed_results = u32::try_from(unclaimed).unwrap_or(u32::MAX);
        self.report.real_delta = real_delta;
        self.report.delta = plan.delta;
        self.report.clamped = plan.clamped;
        self.report.dropped = plan.dropped;
        self.report.backlog = plan.backlog;
        self.report.slowed = plan.slowed;
        self.report.fixed_steps = plan.steps;

        // 2. The phases.
        self.phase(Phase::First);
        self.phase(Phase::PreUpdate);
        for _ in 0..plan.steps {
            self.write_fixed_time(fixed);
            self.phase(Phase::FixedUpdate);
            fixed.step = fixed.step.next().unwrap_or(fixed.step);
        }
        fixed.alpha = plan.alpha;
        fixed.backlog = plan.backlog;
        self.write_fixed_time(fixed);
        self.phase(Phase::Update);
        self.phase(Phase::PostUpdate);
        self.phase(Phase::Extract);
        if !suspended {
            self.render_stage();
        }
        self.phase(Phase::Last);

        // 3. The end of the frame: exit requests, events, the report.
        if let Some(events) = self.world.resource::<Events<AppExit>>()
            && self.exit_cursor.read(&events).next().is_some()
        {
            self.exit_requested = true;
        }
        self.world.update_events();

        self.totals.frames = self.totals.frames.saturating_add(1);
        self.totals.fixed_steps = self
            .totals
            .fixed_steps
            .saturating_add(u64::from(plan.steps));
        self.totals.dropped = self.totals.dropped.saturating_add(plan.dropped);
        self.totals.clamped = self.totals.clamped.saturating_add(plan.clamped);
        self.totals.faults = self.report.totals.faults;
        for (total, line) in self.module_faults.iter_mut().zip(&self.report.modules) {
            *total = line.faults_total;
        }
        self.report.totals = self.totals;
        self.report.frame_time = frame_started.elapsed();
        match self.world.resource_mut::<RuntimeReport>() {
            Some(published) => mem::swap(published, &mut self.report),
            None => {
                // A system removed it: publish a copy (allocates, once).
                self.world.insert_resource(self.report.clone());
            }
        }
        self.frame = frame.next().unwrap_or(Tick::new(u64::MAX));
        Ok(())
    }

    fn write_fixed_time(&mut self, fixed: FixedTime) {
        match self.world.resource_mut::<FixedTime>() {
            Some(stored) => *stored = fixed,
            None => {
                self.world.insert_resource(fixed);
            }
        }
    }

    fn phase(&mut self, phase: Phase) {
        run_phase(
            phase,
            self.schedules.get_mut(phase),
            self.steps.get_mut(phase),
            &mut self.world,
            &self.pool,
            &self.modules,
            &self.systems,
            &mut self.report,
        );
    }

    /// The render stage (sequential, DECISIONS #11, #14): the render buffers are swapped out of
    /// the world, then every render task of a running module consumes them, in registration
    /// order.
    fn render_stage(&mut self) {
        let started = Instant::now();
        let missing = self.render_input.exchange(&mut self.world);
        self.report.missing_buffers = u32::try_from(missing).unwrap_or(u32::MAX);
        let frame = self.report.frame;
        for entry in &mut self.render_tasks {
            if !is_running(&self.modules, entry.module) {
                continue;
            }
            let task_started = Instant::now();
            let task = &mut entry.task;
            let (pool, input) = (&self.pool, &mut self.render_input);
            let outcome = panic::catch_unwind(AssertUnwindSafe(|| task.run(pool, input)));
            let error = match outcome {
                Ok(Ok(_)) => None,
                Ok(Err(error)) => Some(error),
                Err(payload) => Some(RuntimeError::Panicked {
                    name: entry.name.clone(),
                    message: panic_message(payload.as_ref()),
                }),
            };
            if let Some(error) = error {
                self.report.record(FaultRecord::new(
                    Some(entry.module),
                    FaultUnit::RenderTask,
                    frame,
                    error,
                ));
            }
            add_module_time(&mut self.report, entry.module, task_started.elapsed());
        }
        self.report.render_stage = started.elapsed();
    }

    /// Runs the app with `runner`: starts it if it is only built, lets the runner drive frames,
    /// then stops it (also when the runner fails).
    ///
    /// ```
    /// use pragma_runtime_app::{App, AppConfig, HeadlessRunner};
    /// use pragma_runtime_app::core::Lifecycle;
    ///
    /// let mut app = App::builder(AppConfig::default().with_workers(1))?.build()?;
    /// let summary = app.run(HeadlessRunner::frames(10))?;
    /// assert_eq!(summary.frames, 10);
    /// assert_eq!(app.lifecycle(), Lifecycle::Stopped);
    /// # Ok::<(), pragma_runtime_app::core::RuntimeError>(())
    /// ```
    ///
    /// # Errors
    ///
    /// The errors of [`start`](Self::start), of the runner, then of [`stop`](Self::stop).
    pub fn run(&mut self, runner: impl Runner) -> Result<RunSummary, RuntimeError> {
        if self.lifecycle == Lifecycle::Built {
            if let Some(dir) = runner.data_dir() {
                self.set_data_dir(dir)?;
            }
            self.start()?;
        }
        let result = runner.run(self);
        let stopped = self.stop();
        let summary = result?;
        stopped?;
        Ok(summary)
    }
}
