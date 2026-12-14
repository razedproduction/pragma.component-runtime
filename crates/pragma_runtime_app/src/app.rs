//! `App` and `AppBuilder` (DECISIONS #2, #9, #10).

use std::fmt;
use std::panic::{self, AssertUnwindSafe};
use std::time::Duration;

use crate::config::AppConfig;
use crate::core::pragma_core::base::Tick;
use crate::core::pragma_core::jobs::ThreadPool;
use crate::core::pragma_core::tasks::Executor;
use crate::core::pragma_ecs::{EventCursor, Events, Res, Schedule, World};
use crate::core::{
    AppExit, AsyncResults, BuildCx, Callback, Criticality, Dependency, FaultRecord, FixedTime,
    FrameTime, Lifecycle, Module, ModuleId, ModuleState, PerPhase, Registered, Registry,
    RenderInput, RenderTaskEntry, ReportTotals, RuntimeError, RuntimeReport, StepEntry,
    SystemTable, TimeControl, call_module, panic_message, validate_name,
};
use crate::fixed::FixedStep;
use crate::graph::{ModuleNode, module_order};

/// What a module says about itself, read once at build.
struct Description {
    name: &'static str,
    dependencies: Vec<Dependency>,
    criticality: Criticality,
}

/// Reads a module's name, dependencies and criticality, catching a panic in any of them
/// ([`Callback::Describe`]).
fn describe(module: &dyn Module) -> Result<Description, RuntimeError> {
    let name = panic::catch_unwind(AssertUnwindSafe(|| module.name())).map_err(|payload| {
        RuntimeError::ModulePanicked {
            module: "<unnamed>",
            callback: Callback::Describe,
            message: panic_message(payload.as_ref()),
        }
    })?;
    call_module(name, Callback::Describe, || {
        let declared = module.dependencies();
        let mut dependencies = Vec::new();
        dependencies
            .try_reserve(declared.len())
            .map_err(|_| RuntimeError::OutOfMemory {
                what: "the module graph",
            })?;
        dependencies.extend_from_slice(declared);
        Ok(Description {
            name,
            dependencies,
            criticality: module.criticality(),
        })
    })
    .map_err(|error| match error {
        // The describing calls cannot fail on their own; only a panic or the copy can.
        RuntimeError::ModuleFailed { source, .. } => *source,
        other => other,
    })
}

/// A module of a built app with what the app tracks about it.
pub(crate) struct ModuleSlot {
    pub(crate) module: Box<dyn Module>,
    pub(crate) name: &'static str,
    pub(crate) criticality: Criticality,
    pub(crate) state: ModuleState,
}

/// Builds an [`App`]: holds the pool, the executor and the world from the start, so modules can
/// be configured against them, and the modules until [`build`](Self::build) validates them.
///
/// ```
/// use pragma_runtime_app::{App, AppConfig};
/// use pragma_runtime_app::core::{BuildCx, Module, RuntimeError};
///
/// struct Game;
/// impl Module for Game {
///     fn name(&self) -> &'static str { "game" }
///     fn build(&mut self, _: &mut BuildCx<'_>) -> Result<(), RuntimeError> { Ok(()) }
/// }
///
/// let mut builder = App::builder(AppConfig::default().with_workers(1))?.module(Game)?;
/// builder.world_mut().insert_resource(42_u32);
/// let app = builder.build()?;
/// assert_eq!(app.module_names().collect::<Vec<_>>(), ["game"]);
/// # Ok::<(), RuntimeError>(())
/// ```
pub struct AppBuilder {
    config: AppConfig,
    modules: Vec<Box<dyn Module>>,
    world: World,
    executor: Executor,
    pool: ThreadPool,
}

impl fmt::Debug for AppBuilder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AppBuilder")
            .field("config", &self.config)
            .field(
                "modules",
                &self.modules.iter().map(|m| m.name()).collect::<Vec<_>>(),
            )
            .finish_non_exhaustive()
    }
}

impl AppBuilder {
    /// Adds a module. Its name and dependencies are checked by [`build`](Self::build).
    ///
    /// ```
    /// # use pragma_runtime_app::{App, AppConfig};
    /// # use pragma_runtime_app::core::{BuildCx, Module, RuntimeError};
    /// # struct Game;
    /// # impl Module for Game {
    /// #     fn name(&self) -> &'static str { "game" }
    /// #     fn build(&mut self, _: &mut BuildCx<'_>) -> Result<(), RuntimeError> { Ok(()) }
    /// # }
    /// let app = App::builder(AppConfig::default().with_workers(1))?.module(Game)?.build()?;
    /// # Ok::<(), RuntimeError>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`RuntimeError::OutOfMemory`] if the module list cannot grow.
    pub fn module(mut self, module: impl Module) -> Result<Self, RuntimeError> {
        self.add_module(module)?;
        Ok(self)
    }

    /// Adds a module through a reference, for registration in a loop or a helper.
    ///
    /// ```
    /// # use pragma_runtime_app::{App, AppConfig};
    /// # use pragma_runtime_app::core::{BuildCx, Module, RuntimeError};
    /// struct Level(&'static str);
    /// impl Module for Level {
    ///     fn name(&self) -> &'static str { self.0 }
    ///     fn build(&mut self, _: &mut BuildCx<'_>) -> Result<(), RuntimeError> { Ok(()) }
    /// }
    /// let mut builder = App::builder(AppConfig::default().with_workers(1))?;
    /// for name in ["level.a", "level.b"] {
    ///     builder.add_module(Level(name))?;
    /// }
    /// assert_eq!(builder.build()?.module_names().count(), 2);
    /// # Ok::<(), RuntimeError>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`RuntimeError::OutOfMemory`] if the module list cannot grow.
    pub fn add_module(&mut self, module: impl Module) -> Result<&mut Self, RuntimeError> {
        self.modules
            .try_reserve(1)
            .map_err(|_| RuntimeError::OutOfMemory {
                what: "the module list",
            })?;
        self.modules.push(Box::new(module));
        Ok(self)
    }

    /// The world, for setup before the modules are built.
    ///
    /// ```
    /// # use pragma_runtime_app::{App, AppConfig};
    /// let mut builder = App::builder(AppConfig::default().with_workers(1))?;
    /// builder.world_mut().spawn()?;
    /// # Ok::<(), pragma_runtime_app::core::RuntimeError>(())
    /// ```
    pub fn world_mut(&mut self) -> &mut World {
        &mut self.world
    }

    /// The engine's thread pool.
    ///
    /// ```
    /// # use pragma_runtime_app::{App, AppConfig};
    /// let builder = App::builder(AppConfig::default().with_workers(2))?;
    /// assert_eq!(builder.pool().workers(), 2);
    /// # Ok::<(), pragma_runtime_app::core::RuntimeError>(())
    /// ```
    #[must_use]
    pub fn pool(&self) -> &ThreadPool {
        &self.pool
    }

    /// Validates the module graph, builds every module in graph order and every phase schedule.
    /// Nothing is acquired yet ([`App::start`] does that), so a failure leaves nothing to
    /// release.
    ///
    /// ```
    /// use pragma_runtime_app::{App, AppConfig};
    /// use pragma_runtime_app::core::{BuildCx, Dependency, Module, RuntimeError};
    ///
    /// struct Combat;
    /// impl Module for Combat {
    ///     fn name(&self) -> &'static str { "game.combat" }
    ///     fn dependencies(&self) -> &[Dependency] {
    ///         const DEPENDENCIES: &[Dependency] = &[Dependency::required("game.physics")];
    ///         DEPENDENCIES
    ///     }
    ///     fn build(&mut self, _: &mut BuildCx<'_>) -> Result<(), RuntimeError> { Ok(()) }
    /// }
    ///
    /// let error = App::builder(AppConfig::default().with_workers(1))?.module(Combat)?.build().unwrap_err();
    /// assert_eq!(
    ///     error,
    ///     RuntimeError::MissingDependency { module: "game.combat", dependency: "game.physics" }
    /// );
    /// # Ok::<(), RuntimeError>(())
    /// ```
    ///
    /// # Errors
    ///
    /// The module graph's errors, in this precedence: [`RuntimeError::InvalidName`] (a module
    /// name that is empty or has `/`) → [`RuntimeError::DuplicateModule`] →
    /// [`RuntimeError::MissingDependency`] → [`RuntimeError::DependencyCycle`]; then the first
    /// module (in graph order) whose `build` fails ([`RuntimeError::ModuleFailed`]) or panics
    /// ([`RuntimeError::ModulePanicked`]); then [`RuntimeError::Schedule`] for the first phase
    /// whose schedule does not build.
    pub fn build(self) -> Result<App, RuntimeError> {
        let Self {
            config,
            modules,
            mut world,
            executor,
            pool,
        } = self;
        // Every module describes itself once; a panic there is the module's fault, not a crash
        // of the builder (fault-tolerance RT1).
        let mut descriptions = Vec::new();
        descriptions
            .try_reserve(modules.len())
            .map_err(|_| RuntimeError::OutOfMemory {
                what: "the module graph",
            })?;
        for module in &modules {
            descriptions.push(describe(module.as_ref())?);
        }
        for description in &descriptions {
            validate_name(description.name, description.name)?;
        }
        let order = {
            let mut nodes = Vec::new();
            nodes
                .try_reserve(descriptions.len())
                .map_err(|_| RuntimeError::OutOfMemory {
                    what: "the module graph",
                })?;
            nodes.extend(descriptions.iter().map(|d| ModuleNode {
                name: d.name,
                dependencies: &d.dependencies,
            }));
            module_order(&nodes)?
        };

        let mut unordered: Vec<Option<Box<dyn Module>>> = modules.into_iter().map(Some).collect();
        let mut slots = Vec::new();
        slots
            .try_reserve(order.len())
            .map_err(|_| RuntimeError::OutOfMemory {
                what: "the module list",
            })?;
        for index in order {
            if let (Some(module), Some(description)) = (
                unordered.get_mut(index).and_then(Option::take),
                descriptions.get(index),
            ) {
                slots.push(ModuleSlot {
                    name: description.name,
                    criticality: description.criticality,
                    state: ModuleState::Built,
                    module,
                });
            }
        }

        let mut registry = Registry::new();
        for (index, slot) in slots.iter_mut().enumerate() {
            let id =
                ModuleId::new(
                    u32::try_from(index).map_err(|_| RuntimeError::InvalidConfig {
                        reason: "more than u32::MAX modules",
                    })?,
                );
            let name = slot.name;
            let module = &mut slot.module;
            call_module(name, Callback::Build, || {
                module.build(&mut BuildCx::new(id, name, &mut registry, &mut world))
            })?;
        }
        let Registered {
            schedules,
            systems,
            steps,
            render_tasks,
            render_input,
            ..
        } = registry.build()?;

        // The runtime's resources; modules may have inserted their own values at build.
        let fixed = FixedStep::new(*config.time())?;
        let report = RuntimeReport::new(slots.iter().map(|m| (m.name, m.state)))?;
        world.insert_resource(report.clone());
        world.insert_resource(FrameTime::default());
        world.insert_resource(FixedTime::new(config.time().fixed_dt()));
        if !world.contains_resource::<TimeControl>() {
            world.insert_resource(TimeControl::default());
        }
        if !world.contains_resource::<AsyncResults>() {
            world.insert_resource(AsyncResults::default());
        }
        if !world.contains_resource::<Events<AppExit>>() {
            world.insert_resource(Events::<AppExit>::new());
        }
        let mut module_faults = Vec::new();
        module_faults
            .try_reserve(slots.len())
            .map_err(|_| RuntimeError::OutOfMemory {
                what: "the runtime report",
            })?;
        module_faults.resize(slots.len(), 0);

        Ok(App {
            modules: slots,
            schedules,
            steps,
            render_tasks,
            render_input,
            systems,
            fixed,
            report,
            totals: ReportTotals::default(),
            module_faults,
            lifecycle_faults: Vec::new(),
            report_start_faults: false,
            frame: Tick::ZERO,
            last_now: Duration::ZERO,
            elapsed: Duration::ZERO,
            exit_cursor: EventCursor::default(),
            exit_requested: false,
            pending_steps: 0,
            lifecycle: Lifecycle::Built,
            config,
            world,
            executor,
            pool,
        })
    }
}

/// The engine: the one owner of the thread pool, the executor, the `World` and the modules
/// (DECISIONS #2, #7, #9).
///
/// Built by an [`AppBuilder`], which validates the module graph and every phase schedule;
/// [`start`](Self::start) starts the modules, [`frame`](Self::frame) runs one frame from a
/// [`FrameInput`](crate::core::FrameInput), [`stop`](Self::stop) stops the modules in reverse
/// order (also on drop). [`run`](Self::run) does all three with a [`Runner`](crate::Runner).
///
/// ```
/// use pragma_runtime_app::{App, AppConfig};
///
/// let app = App::builder(AppConfig::default().with_workers(1))?.build()?;
/// assert_eq!(app.module_names().count(), 0);
/// assert_eq!(app.pool().workers(), 1);
/// # Ok::<(), pragma_runtime_app::core::RuntimeError>(())
/// ```
pub struct App {
    // Fields drop in declaration order: the modules, schedules, steps and render tasks, then the
    // world, the executor, and the pool last (pragma_core's shutdown order).
    pub(crate) modules: Vec<ModuleSlot>,
    pub(crate) schedules: PerPhase<Schedule>,
    pub(crate) steps: PerPhase<Vec<StepEntry>>,
    pub(crate) render_tasks: Vec<RenderTaskEntry>,
    pub(crate) render_input: RenderInput,
    pub(crate) systems: SystemTable,
    pub(crate) fixed: FixedStep,
    /// The report being written; swapped with the world's at the end of every frame.
    pub(crate) report: RuntimeReport,
    pub(crate) totals: ReportTotals,
    pub(crate) module_faults: Vec<u64>,
    /// Faults of `start` and `stop`, kept for the app's owner.
    pub(crate) lifecycle_faults: Vec<FaultRecord>,
    /// Whether the next frame's report starts with the faults of `start`.
    pub(crate) report_start_faults: bool,
    pub(crate) frame: Tick,
    pub(crate) last_now: Duration,
    pub(crate) elapsed: Duration,
    pub(crate) exit_cursor: EventCursor<AppExit>,
    pub(crate) exit_requested: bool,
    /// Fixed steps asked for by `ControlEvent::Step` and not run yet.
    pub(crate) pending_steps: u32,
    pub(crate) lifecycle: Lifecycle,
    pub(crate) config: AppConfig,
    pub(crate) world: World,
    pub(crate) executor: Executor,
    pub(crate) pool: ThreadPool,
}

impl Drop for App {
    /// A running app is stopped in order (DECISIONS #10): every started module's `stop` runs in
    /// reverse order.
    fn drop(&mut self) {
        if matches!(self.lifecycle, Lifecycle::Running | Lifecycle::Suspended) {
            let _ = self.stop();
        }
    }
}

impl fmt::Debug for App {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("App")
            .field("lifecycle", &self.lifecycle)
            .field(
                "modules",
                &self
                    .modules
                    .iter()
                    .map(|m| (m.name, m.state))
                    .collect::<Vec<_>>(),
            )
            .field("systems", &self.systems.len())
            .finish_non_exhaustive()
    }
}

impl App {
    /// Starts building an app: creates the thread pool, the executor and the world from
    /// `config`.
    ///
    /// ```
    /// use pragma_runtime_app::{App, AppConfig};
    ///
    /// let builder = App::builder(AppConfig::default().with_workers(1))?;
    /// # let _ = builder;
    /// assert!(App::builder(AppConfig::default().with_workers(0)).is_err());
    /// # Ok::<(), pragma_runtime_app::core::RuntimeError>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`RuntimeError::Pool`] if the pool cannot start (an invalid configuration, a thread the
    /// OS refused); [`RuntimeError::Async`] if the executor configuration is invalid.
    pub fn builder(config: AppConfig) -> Result<AppBuilder, RuntimeError> {
        let pool = ThreadPool::new(config.pool().clone())?;
        let executor = Executor::new(&pool, config.executor().clone())?;
        Ok(AppBuilder {
            config,
            modules: Vec::new(),
            world: World::new(),
            executor,
            pool,
        })
    }

    /// The modules' names in build and start order.
    ///
    /// ```
    /// # use pragma_runtime_app::{App, AppConfig};
    /// let app = App::builder(AppConfig::default().with_workers(1))?.build()?;
    /// assert!(app.module_names().next().is_none());
    /// # Ok::<(), pragma_runtime_app::core::RuntimeError>(())
    /// ```
    pub fn module_names(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.modules.iter().map(|m| m.name)
    }

    /// The state of module `name`.
    ///
    /// ```
    /// # use pragma_runtime_app::{App, AppConfig};
    /// let app = App::builder(AppConfig::default().with_workers(1))?.build()?;
    /// assert_eq!(app.module_state("absent"), None);
    /// # Ok::<(), pragma_runtime_app::core::RuntimeError>(())
    /// ```
    #[must_use]
    pub fn module_state(&self, name: &str) -> Option<ModuleState> {
        self.modules
            .iter()
            .find(|m| m.name == name)
            .map(|m| m.state)
    }

    /// The app's lifecycle state.
    ///
    /// ```
    /// use pragma_runtime_app::{App, AppConfig};
    /// use pragma_runtime_app::core::Lifecycle;
    ///
    /// let app = App::builder(AppConfig::default().with_workers(1))?.build()?;
    /// assert_eq!(app.lifecycle(), Lifecycle::Built);
    /// # Ok::<(), pragma_runtime_app::core::RuntimeError>(())
    /// ```
    #[must_use]
    pub fn lifecycle(&self) -> Lifecycle {
        self.lifecycle
    }

    /// The table from every system to its module.
    ///
    /// ```
    /// # use pragma_runtime_app::{App, AppConfig};
    /// let app = App::builder(AppConfig::default().with_workers(1))?.build()?;
    /// assert!(app.systems().is_empty());
    /// # Ok::<(), pragma_runtime_app::core::RuntimeError>(())
    /// ```
    #[must_use]
    pub fn systems(&self) -> &SystemTable {
        &self.systems
    }

    /// The configuration the app was built from.
    ///
    /// ```
    /// # use pragma_runtime_app::{App, AppConfig};
    /// let app = App::builder(AppConfig::default().with_workers(1))?.build()?;
    /// assert_eq!(app.config().pool().workers(), 1);
    /// # Ok::<(), pragma_runtime_app::core::RuntimeError>(())
    /// ```
    #[must_use]
    pub fn config(&self) -> &AppConfig {
        &self.config
    }

    /// The world. Between frames the app's owner may read it freely.
    ///
    /// ```
    /// # use pragma_runtime_app::{App, AppConfig};
    /// let app = App::builder(AppConfig::default().with_workers(1))?.build()?;
    /// assert!(!app.world().contains_resource::<u8>());
    /// # Ok::<(), pragma_runtime_app::core::RuntimeError>(())
    /// ```
    #[must_use]
    pub fn world(&self) -> &World {
        &self.world
    }

    /// The world, mutably: changes between frames (a level loaded by a tool, a test's setup).
    ///
    /// ```
    /// # use pragma_runtime_app::{App, AppConfig};
    /// let mut app = App::builder(AppConfig::default().with_workers(1))?.build()?;
    /// app.world_mut().insert_resource(1_u8);
    /// # Ok::<(), pragma_runtime_app::core::RuntimeError>(())
    /// ```
    pub fn world_mut(&mut self) -> &mut World {
        &mut self.world
    }

    /// The engine's thread pool.
    ///
    /// ```
    /// # use pragma_runtime_app::{App, AppConfig};
    /// let app = App::builder(AppConfig::default().with_workers(2))?.build()?;
    /// assert_eq!(app.pool().workers(), 2);
    /// # Ok::<(), pragma_runtime_app::core::RuntimeError>(())
    /// ```
    #[must_use]
    pub fn pool(&self) -> &ThreadPool {
        &self.pool
    }

    /// The report of the last frame (a world resource); `None` only if a system removed it.
    ///
    /// ```
    /// # use pragma_runtime_app::{App, AppConfig, HeadlessRunner};
    /// let mut app = App::builder(AppConfig::default().with_workers(1))?.build()?;
    /// app.run(HeadlessRunner::frames(3))?;
    /// assert_eq!(app.report().map(|r| r.totals.frames), Some(3));
    /// # Ok::<(), pragma_runtime_app::core::RuntimeError>(())
    /// ```
    #[must_use]
    pub fn report(&self) -> Option<Res<'_, RuntimeReport>> {
        self.world.resource::<RuntimeReport>()
    }

    /// The faults of module callbacks at `start` and `stop` that did not stop the app (an
    /// optional module that failed to start, a `stop` that failed), in the order they happened.
    /// Faults at `start` also open the first frame's report.
    ///
    /// ```
    /// # use pragma_runtime_app::{App, AppConfig};
    /// let app = App::builder(AppConfig::default().with_workers(1))?.build()?;
    /// assert!(app.lifecycle_faults().is_empty());
    /// # Ok::<(), pragma_runtime_app::core::RuntimeError>(())
    /// ```
    #[must_use]
    pub fn lifecycle_faults(&self) -> &[FaultRecord] {
        &self.lifecycle_faults
    }

    /// Whether the app was asked to end: by an [`AppExit`] event or a
    /// [`ControlEvent::Exit`](crate::core::ControlEvent::Exit). Runners stop on it.
    ///
    /// ```
    /// # use pragma_runtime_app::{App, AppConfig};
    /// let mut app = App::builder(AppConfig::default().with_workers(1))?.build()?;
    /// assert!(!app.exit_requested());
    /// app.request_exit();
    /// assert!(app.exit_requested());
    /// # Ok::<(), pragma_runtime_app::core::RuntimeError>(())
    /// ```
    #[must_use]
    pub fn exit_requested(&self) -> bool {
        self.exit_requested
    }

    /// Asks the app to end (as [`AppExit`] does from a system).
    ///
    /// ```
    /// # use pragma_runtime_app::{App, AppConfig};
    /// let mut app = App::builder(AppConfig::default().with_workers(1))?.build()?;
    /// app.request_exit();
    /// # Ok::<(), pragma_runtime_app::core::RuntimeError>(())
    /// ```
    pub fn request_exit(&mut self) {
        self.exit_requested = true;
    }

    /// Where the app keeps its files: [`AppConfig::data_dir`], or what
    /// [`set_data_dir`](Self::set_data_dir) put there before the start. From the start on it is
    /// also the [`DataDir`](crate::core::DataDir) resource.
    ///
    /// ```
    /// use std::path::Path;
    /// use pragma_runtime_app::{App, AppConfig};
    /// let app = App::builder(AppConfig::default().with_workers(1).with_data_dir("d"))?.build()?;
    /// assert_eq!(app.data_dir(), Path::new("d"));
    /// # Ok::<(), pragma_runtime_app::core::RuntimeError>(())
    /// ```
    #[must_use]
    pub fn data_dir(&self) -> &std::path::Path {
        self.config.data_dir()
    }

    /// Sets the data directory: what a runner that knows the OS's per-user directory does
    /// before the app starts ([`Runner::data_dir`](crate::Runner::data_dir), DECISIONS #20,
    /// #36).
    ///
    /// ```
    /// use std::path::Path;
    /// use pragma_runtime_app::{App, AppConfig};
    /// use pragma_runtime_app::core::DataDir;
    ///
    /// let mut app = App::builder(AppConfig::default().with_workers(1))?.build()?;
    /// app.set_data_dir("/home/player/.local/share/game")?;
    /// app.start()?;
    /// assert_eq!(app.world().resource::<DataDir>().map(|d| d.path().to_owned()), Some("/home/player/.local/share/game".into()));
    /// assert!(app.set_data_dir("elsewhere").is_err()); // too late
    /// # Ok::<(), pragma_runtime_app::core::RuntimeError>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`RuntimeError::InvalidState`] once the app has started.
    pub fn set_data_dir(&mut self, dir: impl Into<std::path::PathBuf>) -> Result<(), RuntimeError> {
        if self.lifecycle != Lifecycle::Built {
            return Err(RuntimeError::InvalidState {
                operation: "set_data_dir",
                state: self.lifecycle,
            });
        }
        self.config.set_data_dir(crate::core::DataDir::new(dir));
        Ok(())
    }

    /// Whether the app is suspended ([`Lifecycle::Suspended`]).
    ///
    /// ```
    /// use pragma_runtime_app::{App, AppConfig};
    /// use pragma_runtime_app::core::{ControlEvent, FrameInput};
    ///
    /// let mut app = App::builder(AppConfig::default().with_workers(1))?.build()?;
    /// app.start()?;
    /// let mut input = FrameInput::new();
    /// input.control.push(ControlEvent::Suspend);
    /// app.frame(&mut input)?;
    /// assert!(app.is_suspended());
    /// # Ok::<(), pragma_runtime_app::core::RuntimeError>(())
    /// ```
    #[must_use]
    pub fn is_suspended(&self) -> bool {
        self.lifecycle == Lifecycle::Suspended
    }

    /// The engine's async executor.
    ///
    /// ```
    /// # use pragma_runtime_app::{App, AppConfig};
    /// let app = App::builder(AppConfig::default().with_workers(1))?.build()?;
    /// assert!(app.executor().is_alive());
    /// # Ok::<(), pragma_runtime_app::core::RuntimeError>(())
    /// ```
    #[must_use]
    pub fn executor(&self) -> &Executor {
        &self.executor
    }
}
