//! `RuntimeReport`: what happened in a frame (DECISIONS #30). The M1 skeleton: times, the fixed
//! step, dropped time and the faults the frame contained; M2 and M5 complete it.

use std::time::Duration;

use pragma_core::base::Tick;

use crate::error::{Callback, RuntimeError};
use crate::module::{ModuleId, ModuleState};
use crate::phase::{PerPhase, Phase};

/// Where a fault happened.
///
/// ```
/// use pragma_runtime_core::{FaultUnit, Phase};
///
/// assert_ne!(FaultUnit::System(Phase::Update), FaultUnit::ExclusiveStep(Phase::Update));
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum FaultUnit {
    /// A system of the phase (attributed through the system table).
    System(Phase),
    /// The phase's schedule as a whole (a failure no system is named in: a pool error, out of
    /// memory before any system ran).
    Phase(Phase),
    /// An exclusive step of the phase.
    ExclusiveStep(Phase),
    /// A render task.
    RenderTask,
    /// A module callback.
    Callback(Callback),
}

/// A fault the runtime contained: the module it belongs to (when known), where, in which frame,
/// and the error. M2 turns these into the supervisor's `Fault`s with recovery actions.
///
/// ```
/// use pragma_runtime_core::pragma_core::base::Tick;
/// use pragma_runtime_core::{FaultRecord, FaultUnit, ModuleId, Phase, RuntimeError};
///
/// let fault = FaultRecord::new(
///     Some(ModuleId::new(0)),
///     FaultUnit::ExclusiveStep(Phase::PostUpdate),
///     Tick::new(12),
///     RuntimeError::custom("no free slot"),
/// );
/// assert_eq!(fault.frame.get(), 12);
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct FaultRecord {
    /// The module, if the fault could be attributed.
    pub module: Option<ModuleId>,
    /// Where.
    pub unit: FaultUnit,
    /// The frame (0 for faults at `start`).
    pub frame: Tick,
    /// What happened.
    pub error: RuntimeError,
}

impl FaultRecord {
    /// A fault record.
    ///
    /// ```
    /// use pragma_runtime_core::pragma_core::base::Tick;
    /// use pragma_runtime_core::{Callback, FaultRecord, FaultUnit, RuntimeError};
    ///
    /// let fault = FaultRecord::new(None, FaultUnit::Callback(Callback::Stop), Tick::ZERO, RuntimeError::custom("x"));
    /// assert!(fault.module.is_none());
    /// ```
    #[must_use]
    pub fn new(
        module: Option<ModuleId>,
        unit: FaultUnit,
        frame: Tick,
        error: RuntimeError,
    ) -> Self {
        Self {
            module,
            unit,
            frame,
            error,
        }
    }
}

/// A module's line in the report.
///
/// ```
/// use pragma_runtime_core::{ModuleState, RuntimeReport};
///
/// let report = RuntimeReport::new([("game", ModuleState::Running)])?;
/// let game = report.module("game").unwrap();
/// assert_eq!((game.faults, game.state), (0, ModuleState::Running));
/// # Ok::<(), pragma_runtime_core::RuntimeError>(())
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ModuleReport {
    /// The module's name.
    pub name: &'static str,
    /// Its state at the end of the frame.
    pub state: ModuleState,
    /// The time of its exclusive steps and render tasks this frame. Its systems' time is part of
    /// the phase times: a system cannot be wrapped to time it (`IntoSystem` is sealed).
    pub time: Duration,
    /// Its faults this frame.
    pub faults: u32,
    /// Its faults since start.
    pub faults_total: u64,
}

/// Totals since start.
///
/// ```
/// let totals = pragma_runtime_core::ReportTotals::default();
/// assert_eq!(totals.frames, 0);
/// ```
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct ReportTotals {
    /// Frames run.
    pub frames: u64,
    /// Fixed steps run.
    pub fixed_steps: u64,
    /// Virtual time the overrun policy dropped.
    pub dropped: Duration,
    /// Real time `max_delta` cut off.
    pub clamped: Duration,
    /// Faults.
    pub faults: u64,
}

/// What happened in the last frame: a world resource, rewritten at the end of every frame
/// without allocating (DECISIONS #30). Systems read the previous frame's report; the app's
/// owner reads the last one after a frame.
///
/// ```
/// use pragma_runtime_core::{ModuleState, Phase, RuntimeReport};
///
/// let report = RuntimeReport::new([("physics", ModuleState::Running)])?;
/// assert_eq!(*report.phases.get(Phase::FixedUpdate), std::time::Duration::ZERO);
/// assert!(report.faults.is_empty());
/// assert_eq!(report.modules.len(), 1);
/// # Ok::<(), pragma_runtime_core::RuntimeError>(())
/// ```
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct RuntimeReport {
    /// The frame's index.
    pub frame: Tick,
    /// The wall time of the whole frame.
    pub frame_time: Duration,
    /// The wall time of each phase, its exclusive steps included; `FixedUpdate` is the sum over
    /// the frame's fixed steps.
    pub phases: PerPhase<Duration>,
    /// The wall time of the render stage.
    pub render_stage: Duration,
    /// The fixed steps run.
    pub fixed_steps: u32,
    /// The measured real delta.
    pub real_delta: Duration,
    /// The virtual delta.
    pub delta: Duration,
    /// The real time `max_delta` cut off.
    pub clamped: Duration,
    /// The virtual time the overrun policy dropped.
    pub dropped: Duration,
    /// Whole fixed steps of time carried to the next frames.
    pub backlog: Duration,
    /// Whether the virtual clock was slowed ([`OverrunPolicy::SlowDown`](crate::OverrunPolicy)).
    pub slowed: bool,
    /// The faults the frame contained, up to [`FAULT_CAPACITY`](Self::FAULT_CAPACITY).
    pub faults: Vec<FaultRecord>,
    /// Faults beyond the capacity: counted, not kept.
    pub faults_dropped: u32,
    /// Asynchronous results of the previous frame that no system took.
    pub unclaimed_results: u32,
    /// Render buffers the world no longer had at the render stage.
    pub missing_buffers: u32,
    /// Runner events ([`FrameInput::events`](crate::FrameInput::events)) the world could not
    /// take this frame (out of memory).
    pub dropped_events: u32,
    /// One line per module, in module order.
    pub modules: Vec<ModuleReport>,
    /// Totals since start.
    pub totals: ReportTotals,
}

impl RuntimeReport {
    /// The number of faults a report keeps per frame.
    ///
    /// ```
    /// assert_eq!(pragma_runtime_core::RuntimeReport::FAULT_CAPACITY, 32);
    /// ```
    pub const FAULT_CAPACITY: usize = 32;

    /// An empty report for these modules, with every buffer reserved.
    ///
    /// ```
    /// use pragma_runtime_core::RuntimeReport;
    ///
    /// let report = RuntimeReport::new([])?;
    /// assert!(report.faults.capacity() >= RuntimeReport::FAULT_CAPACITY);
    /// # Ok::<(), pragma_runtime_core::RuntimeError>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`RuntimeError::OutOfMemory`] if the buffers cannot be reserved.
    pub fn new(
        modules: impl IntoIterator<Item = (&'static str, ModuleState)>,
    ) -> Result<Self, RuntimeError> {
        let oom = |_| RuntimeError::OutOfMemory {
            what: "the runtime report",
        };
        let mut faults = Vec::new();
        faults.try_reserve(Self::FAULT_CAPACITY).map_err(oom)?;
        let modules = modules.into_iter();
        let mut lines = Vec::new();
        lines.try_reserve(modules.size_hint().0).map_err(oom)?;
        for (name, state) in modules {
            lines.try_reserve(1).map_err(oom)?;
            lines.push(ModuleReport {
                name,
                state,
                time: Duration::ZERO,
                faults: 0,
                faults_total: 0,
            });
        }
        Ok(Self {
            frame: Tick::ZERO,
            frame_time: Duration::ZERO,
            phases: PerPhase::default(),
            render_stage: Duration::ZERO,
            fixed_steps: 0,
            real_delta: Duration::ZERO,
            delta: Duration::ZERO,
            clamped: Duration::ZERO,
            dropped: Duration::ZERO,
            backlog: Duration::ZERO,
            slowed: false,
            faults,
            faults_dropped: 0,
            unclaimed_results: 0,
            missing_buffers: 0,
            dropped_events: 0,
            modules: lines,
            totals: ReportTotals::default(),
        })
    }

    /// Resets the per-frame fields for frame `frame` (the totals and module states stay).
    ///
    /// ```
    /// use pragma_runtime_core::pragma_core::base::Tick;
    /// use pragma_runtime_core::RuntimeReport;
    ///
    /// let mut report = RuntimeReport::new([])?;
    /// report.fixed_steps = 3;
    /// report.begin_frame(Tick::new(1));
    /// assert_eq!((report.frame.get(), report.fixed_steps), (1, 0));
    /// # Ok::<(), pragma_runtime_core::RuntimeError>(())
    /// ```
    pub fn begin_frame(&mut self, frame: Tick) {
        self.frame = frame;
        self.frame_time = Duration::ZERO;
        self.phases = PerPhase::default();
        self.render_stage = Duration::ZERO;
        self.fixed_steps = 0;
        self.real_delta = Duration::ZERO;
        self.delta = Duration::ZERO;
        self.clamped = Duration::ZERO;
        self.dropped = Duration::ZERO;
        self.backlog = Duration::ZERO;
        self.slowed = false;
        self.faults.clear();
        self.faults_dropped = 0;
        self.unclaimed_results = 0;
        self.missing_buffers = 0;
        self.dropped_events = 0;
        for module in &mut self.modules {
            module.time = Duration::ZERO;
            module.faults = 0;
        }
    }

    /// Records a fault: kept if there is room (no allocation), counted either way, and counted
    /// for its module.
    ///
    /// ```
    /// use pragma_runtime_core::pragma_core::base::Tick;
    /// use pragma_runtime_core::{FaultRecord, FaultUnit, ModuleId, ModuleState, Phase, RuntimeError, RuntimeReport};
    ///
    /// let mut report = RuntimeReport::new([("ai", ModuleState::Running)])?;
    /// for _ in 0..40 {
    ///     report.record(FaultRecord::new(
    ///         Some(ModuleId::new(0)),
    ///         FaultUnit::System(Phase::Update),
    ///         Tick::ZERO,
    ///         RuntimeError::custom("x"),
    ///     ));
    /// }
    /// assert_eq!(report.faults.len(), RuntimeReport::FAULT_CAPACITY);
    /// assert_eq!(report.faults_dropped, 8);
    /// assert_eq!(report.module("ai").map(|m| m.faults), Some(40));
    /// # Ok::<(), pragma_runtime_core::RuntimeError>(())
    /// ```
    pub fn record(&mut self, fault: FaultRecord) {
        if let Some(line) = fault.module.and_then(|m| self.modules.get_mut(m.index())) {
            line.faults = line.faults.saturating_add(1);
            line.faults_total = line.faults_total.saturating_add(1);
        }
        self.totals.faults = self.totals.faults.saturating_add(1);
        if self.faults.len() < Self::FAULT_CAPACITY {
            self.faults.push(fault);
        } else {
            self.faults_dropped = self.faults_dropped.saturating_add(1);
        }
    }

    /// The line of module `name`.
    ///
    /// ```
    /// use pragma_runtime_core::RuntimeReport;
    ///
    /// assert!(RuntimeReport::new([])?.module("absent").is_none());
    /// # Ok::<(), pragma_runtime_core::RuntimeError>(())
    /// ```
    #[must_use]
    pub fn module(&self, name: &str) -> Option<&ModuleReport> {
        self.modules.iter().find(|m| m.name == name)
    }
}
