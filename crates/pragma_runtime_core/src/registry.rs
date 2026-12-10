//! What modules register at build, filled through [`BuildCx`](crate::BuildCx) and consumed by
//! the app (DECISIONS #9).

use std::fmt;

use pragma_ecs::{Schedule, ScheduleBuilder};

use crate::error::RuntimeError;
use crate::module::ModuleId;
use crate::phase::{PerPhase, Phase};
use crate::stage::{ExclusiveStep, RenderInput, RenderTask};

fn oom() -> RuntimeError {
    RuntimeError::OutOfMemory {
        what: "the module registry",
    }
}

/// An exclusive step with its module and full name.
///
/// ```
/// use pragma_runtime_core::pragma_core::prelude::ThreadPool;
/// use pragma_runtime_core::pragma_ecs::World;
/// use pragma_runtime_core::{BuildCx, ModuleId, Phase, Registry};
///
/// let (mut registry, mut world) = (Registry::new(), World::new());
/// BuildCx::new(ModuleId::new(0), "game", &mut registry, &mut world)
///     .add_exclusive_step(Phase::Last, "tidy", |_: &mut World, _: &ThreadPool| Ok(()))?;
/// let registered = registry.build()?;
/// assert_eq!(registered.steps.last[0].name, "game/tidy");
/// # Ok::<(), pragma_runtime_core::RuntimeError>(())
/// ```
pub struct StepEntry {
    /// The module that registered it.
    pub module: ModuleId,
    /// `"module/name"`.
    pub name: String,
    /// The step.
    pub step: Box<dyn ExclusiveStep>,
}

impl fmt::Debug for StepEntry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StepEntry")
            .field("module", &self.module)
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

/// A render task with its module and full name.
///
/// ```
/// use pragma_runtime_core::pragma_core::prelude::ThreadPool;
/// use pragma_runtime_core::pragma_ecs::World;
/// use pragma_runtime_core::{BuildCx, ModuleId, Registry, RenderInput, RenderOutcome};
///
/// let (mut registry, mut world) = (Registry::new(), World::new());
/// BuildCx::new(ModuleId::new(0), "audio", &mut registry, &mut world)
///     .add_render_task("mix", |_: &ThreadPool, _: &mut RenderInput| Ok(RenderOutcome::Skipped))?;
/// let registered = registry.build()?;
/// assert_eq!(registered.render_tasks[0].name, "audio/mix");
/// # Ok::<(), pragma_runtime_core::RuntimeError>(())
/// ```
pub struct RenderTaskEntry {
    /// The module that registered it.
    pub module: ModuleId,
    /// `"module/name"`.
    pub name: String,
    /// The task.
    pub task: Box<dyn RenderTask>,
}

impl fmt::Debug for RenderTaskEntry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RenderTaskEntry")
            .field("module", &self.module)
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

/// The table from every system to its module, built at build (fault-tolerance §3.1): a failure
/// names a system, the table names its module, by binary search and without parsing.
///
/// ```
/// use pragma_runtime_core::pragma_ecs::World;
/// use pragma_runtime_core::{BuildCx, ModuleId, Phase, Registry};
///
/// let (mut registry, mut world) = (Registry::new(), World::new());
/// BuildCx::new(ModuleId::new(1), "ai", &mut registry, &mut world)
///     .add_system(Phase::Update, "think", || {})?;
/// let table = registry.build()?.systems;
/// assert_eq!(table.len(), 1);
/// assert_eq!(table.module_of(Phase::Update, "ai/think"), Some(ModuleId::new(1)));
/// assert_eq!(table.module_of(Phase::Last, "ai/think"), None);
/// # Ok::<(), pragma_runtime_core::RuntimeError>(())
/// ```
#[derive(Debug, Default)]
pub struct SystemTable {
    /// Sorted by phase, then name.
    entries: Vec<(Phase, String, ModuleId)>,
}

impl SystemTable {
    /// The module of the system `name` (a full name) in `phase`.
    ///
    /// ```
    /// use pragma_runtime_core::{Phase, SystemTable};
    ///
    /// assert_eq!(SystemTable::default().module_of(Phase::First, "a/b"), None);
    /// ```
    #[must_use]
    pub fn module_of(&self, phase: Phase, name: &str) -> Option<ModuleId> {
        self.entries
            .binary_search_by(|(p, n, _)| p.cmp(&phase).then_with(|| n.as_str().cmp(name)))
            .ok()
            .and_then(|i| self.entries.get(i))
            .map(|(_, _, module)| *module)
    }

    /// The number of systems.
    ///
    /// ```
    /// assert_eq!(pragma_runtime_core::SystemTable::default().len(), 0);
    /// ```
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether there are no systems.
    ///
    /// ```
    /// assert!(pragma_runtime_core::SystemTable::default().is_empty());
    /// ```
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Every system: its phase, full name and module, sorted by phase and name.
    ///
    /// ```
    /// assert_eq!(pragma_runtime_core::SystemTable::default().iter().count(), 0);
    /// ```
    pub fn iter(&self) -> impl Iterator<Item = (Phase, &str, ModuleId)> {
        self.entries
            .iter()
            .map(|(phase, name, module)| (*phase, name.as_str(), *module))
    }
}

/// Everything the modules of an app registered, filled through [`BuildCx`](crate::BuildCx)
/// and turned into [`Registered`] by [`build`](Self::build). The app owns one per build.
///
/// Every phase schedule is built with the manual event update (DECISIONS #34): the app updates
/// every event type once per frame, after `Last`.
///
/// ```
/// use pragma_runtime_core::pragma_ecs::World;
/// use pragma_runtime_core::{BuildCx, ModuleId, Phase, Registry};
///
/// let (mut registry, mut world) = (Registry::new(), World::new());
/// BuildCx::new(ModuleId::new(0), "game", &mut registry, &mut world)
///     .add_system(Phase::First, "read_input", || {})?;
/// let registered = registry.build()?;
/// assert_eq!(registered.schedules.first.len(), 1);
/// assert!(registered.schedules.update.is_empty());
/// # Ok::<(), pragma_runtime_core::RuntimeError>(())
/// ```
#[derive(Debug)]
pub struct Registry {
    builders: PerPhase<ScheduleBuilder>,
    systems: Vec<(Phase, String, ModuleId)>,
    steps: PerPhase<Vec<StepEntry>>,
    render_tasks: Vec<RenderTaskEntry>,
    render_input: RenderInput,
}

impl Default for Registry {
    fn default() -> Self {
        Self::new()
    }
}

impl Registry {
    /// An empty registry.
    ///
    /// ```
    /// let registered = pragma_runtime_core::Registry::new().build()?;
    /// assert!(registered.systems.is_empty());
    /// # Ok::<(), pragma_runtime_core::RuntimeError>(())
    /// ```
    #[must_use]
    pub fn new() -> Self {
        Self {
            builders: PerPhase::from_fn(|_| Schedule::builder().manual_event_update()),
            systems: Vec::new(),
            steps: PerPhase::default(),
            render_tasks: Vec::new(),
            render_input: RenderInput::new(),
        }
    }

    pub(crate) fn builder(&mut self, phase: Phase) -> &mut ScheduleBuilder {
        self.builders.get_mut(phase)
    }

    pub(crate) fn render_input_mut(&mut self) -> &mut RenderInput {
        &mut self.render_input
    }

    pub(crate) fn add_system_entry(
        &mut self,
        phase: Phase,
        name: String,
        module: ModuleId,
    ) -> Result<(), RuntimeError> {
        self.systems.try_reserve(1).map_err(|_| oom())?;
        self.systems.push((phase, name, module));
        Ok(())
    }

    pub(crate) fn add_step(
        &mut self,
        phase: Phase,
        module: ModuleId,
        module_name: &'static str,
        name: String,
        step: Box<dyn ExclusiveStep>,
    ) -> Result<(), RuntimeError> {
        let steps = self.steps.get_mut(phase);
        if steps.iter().any(|s| s.name == name) {
            return Err(RuntimeError::InvalidName {
                module: module_name,
                name,
                reason: "an exclusive step of this name is already registered in this phase",
            });
        }
        steps.try_reserve(1).map_err(|_| oom())?;
        steps.push(StepEntry { module, name, step });
        Ok(())
    }

    pub(crate) fn add_render_task(
        &mut self,
        module: ModuleId,
        module_name: &'static str,
        name: String,
        task: Box<dyn RenderTask>,
    ) -> Result<(), RuntimeError> {
        if self.render_tasks.iter().any(|t| t.name == name) {
            return Err(RuntimeError::InvalidName {
                module: module_name,
                name,
                reason: "a render task of this name is already registered",
            });
        }
        self.render_tasks.try_reserve(1).map_err(|_| oom())?;
        self.render_tasks
            .push(RenderTaskEntry { module, name, task });
        Ok(())
    }

    /// Builds every phase schedule and the system table.
    ///
    /// ```
    /// use pragma_runtime_core::pragma_ecs::{ResMut, World};
    /// use pragma_runtime_core::{BuildCx, ModuleId, Phase, Registry, RuntimeError};
    ///
    /// let (mut registry, mut world) = (Registry::new(), World::new());
    /// let mut cx = BuildCx::new(ModuleId::new(0), "game", &mut registry, &mut world);
    /// cx.add_system(Phase::Update, "a", |_: ResMut<u32>| {})?;
    /// cx.add_system(Phase::Update, "b", |_: ResMut<u32>| {})?; // conflicts with `a`, no order
    /// assert!(matches!(
    ///     registry.build(),
    ///     Err(RuntimeError::Schedule { phase: Phase::Update, .. })
    /// ));
    /// # Ok::<(), RuntimeError>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`RuntimeError::Schedule`] naming the first phase (in frame order) whose schedule does
    /// not build: conflicting systems without an order, an unknown system in an order, a cycle
    /// of orders, a name used twice.
    pub fn build(self) -> Result<Registered, RuntimeError> {
        let Self {
            builders,
            mut systems,
            steps,
            render_tasks,
            render_input,
        } = self;
        let schedules = builders.try_map(|phase, builder| {
            builder
                .build()
                .map_err(|source| RuntimeError::Schedule { phase, source })
        })?;
        systems.sort_unstable_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        Ok(Registered {
            schedules,
            systems: SystemTable { entries: systems },
            steps,
            render_tasks,
            render_input,
        })
    }
}

/// The result of [`Registry::build`]: what the app runs every frame.
///
/// ```
/// let registered = pragma_runtime_core::Registry::new().build()?;
/// assert!(registered.render_tasks.is_empty());
/// assert!(registered.render_input.is_empty());
/// # Ok::<(), pragma_runtime_core::RuntimeError>(())
/// ```
#[derive(Debug)]
#[non_exhaustive]
pub struct Registered {
    /// One schedule per phase.
    pub schedules: PerPhase<Schedule>,
    /// Every system's module.
    pub systems: SystemTable,
    /// The exclusive steps of every phase, in registration order.
    pub steps: PerPhase<Vec<StepEntry>>,
    /// The render tasks, in registration order.
    pub render_tasks: Vec<RenderTaskEntry>,
    /// The render buffers.
    pub render_input: RenderInput,
}
