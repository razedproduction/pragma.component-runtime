//! `App` and `AppBuilder` (DECISIONS #2, #9, #10).

use std::fmt;

use crate::config::AppConfig;
use crate::core::pragma_core::jobs::ThreadPool;
use crate::core::pragma_core::tasks::Executor;
use crate::core::pragma_ecs::World;
use crate::core::{
    BuildCx, Callback, Criticality, Lifecycle, Module, ModuleId, ModuleState, PerPhase, Registered,
    Registry, RenderInput, RenderTaskEntry, RuntimeError, StepEntry, SystemTable, call_module,
    pragma_ecs::Schedule, validate_name,
};
use crate::graph::{ModuleNode, module_order};

/// A module of a built app with what the app tracks about it.
// `criticality` is read by `start` (the next step of M1).
#[allow(dead_code)]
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
        for module in &modules {
            let name = module.name();
            validate_name(name, name)?;
        }
        let order = {
            let mut nodes = Vec::new();
            nodes
                .try_reserve(modules.len())
                .map_err(|_| RuntimeError::OutOfMemory {
                    what: "the module graph",
                })?;
            nodes.extend(modules.iter().map(|m| ModuleNode {
                name: m.name(),
                dependencies: m.dependencies(),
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
            if let Some(module) = unordered.get_mut(index).and_then(Option::take) {
                slots.push(ModuleSlot {
                    name: module.name(),
                    criticality: module.criticality(),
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

        Ok(App {
            modules: slots,
            schedules,
            steps,
            render_tasks,
            render_input,
            systems,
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
/// Built by an [`AppBuilder`], which validates the module graph and every phase schedule.
///
/// ```
/// use pragma_runtime_app::{App, AppConfig};
///
/// let app = App::builder(AppConfig::default().with_workers(1))?.build()?;
/// assert_eq!(app.module_names().count(), 0);
/// assert_eq!(app.pool().workers(), 1);
/// # Ok::<(), pragma_runtime_app::core::RuntimeError>(())
/// ```
// The schedules, steps and render tasks are run by the frame loop (the next step of M1).
#[allow(dead_code)]
pub struct App {
    // Fields drop in declaration order: the modules, schedules, steps and render tasks, then the
    // world, the executor, and the pool last (pragma_core's shutdown order).
    pub(crate) modules: Vec<ModuleSlot>,
    pub(crate) schedules: PerPhase<Schedule>,
    pub(crate) steps: PerPhase<Vec<StepEntry>>,
    pub(crate) render_tasks: Vec<RenderTaskEntry>,
    pub(crate) render_input: RenderInput,
    pub(crate) systems: SystemTable,
    pub(crate) lifecycle: Lifecycle,
    pub(crate) config: AppConfig,
    pub(crate) world: World,
    pub(crate) executor: Executor,
    pub(crate) pool: ThreadPool,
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
