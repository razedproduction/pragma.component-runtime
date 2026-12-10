//! The contexts of module callbacks (DECISIONS #9): concrete types, so registering a system can
//! be generic over `pragma_ecs::IntoSystem`.

use pragma_core::jobs::ThreadPool;
use pragma_core::tasks::Executor;
use pragma_ecs::{IntoSystem, Resource, World};

use crate::error::RuntimeError;
use crate::module::ModuleId;
use crate::phase::Phase;
use crate::registry::Registry;
use crate::stage::{ExclusiveStep, RenderTask};

/// The explicit order of a system relative to others in its phase, given to
/// [`BuildCx::add_system_with`].
///
/// A name without `/` is a system of the same module (`"move"` in module `game` is
/// `"game/move"`); a name with `/` is a full name, which orders against another module's system
/// (`"pragma.physics/step"`). Order matters only for systems whose accesses conflict.
///
/// ```
/// use pragma_runtime_core::SystemOrder;
///
/// let order = SystemOrder::default().after("input").before("pragma.audio/mix");
/// # let _ = order;
/// ```
#[derive(Debug, Default)]
#[must_use]
pub struct SystemOrder {
    after: Vec<String>,
    before: Vec<String>,
}

impl SystemOrder {
    /// The system runs after `system`.
    ///
    /// ```
    /// let _ = pragma_runtime_core::SystemOrder::default().after("game.input/read");
    /// ```
    pub fn after(mut self, system: impl Into<String>) -> Self {
        self.after.push(system.into());
        self
    }

    /// The system runs before `system`.
    ///
    /// ```
    /// let _ = pragma_runtime_core::SystemOrder::default().before("draw");
    /// ```
    pub fn before(mut self, system: impl Into<String>) -> Self {
        self.before.push(system.into());
        self
    }
}

/// The full name of `name` in `module`: as is if it contains `/`, else `module/name`.
fn qualify(module: &str, name: String) -> String {
    if name.contains('/') {
        name
    } else {
        format!("{module}/{name}")
    }
}

/// Checks a local name (of a module, system, step or render task): not empty, without `/`.
///
/// ```
/// use pragma_runtime_core::{RuntimeError, validate_name};
///
/// assert!(validate_name("game", "move").is_ok());
/// assert!(matches!(validate_name("game", "a/b"), Err(RuntimeError::InvalidName { .. })));
/// assert!(validate_name("game", "").is_err());
/// ```
///
/// # Errors
///
/// [`RuntimeError::InvalidName`].
pub fn validate_name(module: &'static str, name: &str) -> Result<(), RuntimeError> {
    let reason = if name.is_empty() {
        "a name must not be empty"
    } else if name.contains('/') {
        "a name must not contain `/` (the runtime prefixes it with the module's name)"
    } else {
        return Ok(());
    };
    Err(RuntimeError::InvalidName {
        module,
        name: name.to_owned(),
        reason,
    })
}

/// The context of [`Module::build`](crate::Module::build): registration of systems into phases,
/// exclusive steps, render tasks and their buffers, and resources. No I/O.
///
/// Everything a module registers is named `"module/name"`; the app keeps a table from every
/// system to its module, so a failure anywhere in a frame is attributed without parsing
/// strings. Schedules use the manual event update (DECISIONS #34): events live for the frame they
/// were sent in and the next one.
///
/// ```
/// use pragma_runtime_core::pragma_ecs::{EcsError, Res, View, World};
/// use pragma_runtime_core::{BuildCx, ModuleId, Phase, Registry, RuntimeError};
///
/// struct Speed(f32);
/// struct Position(f32);
///
/// let mut registry = Registry::new();
/// let mut world = World::new();
/// let mut cx = BuildCx::new(ModuleId::new(0), "game", &mut registry, &mut world);
/// cx.world().insert_resource(Speed(2.0));
/// cx.add_system(Phase::Update, "move", |mut p: View<&mut Position>, s: Res<Speed>| -> Result<(), EcsError> {
///     p.iter_mut()?.for_each(|mut p| p.0 += s.0);
///     Ok(())
/// })?;
/// cx.add_system_with(Phase::Update, "report", |_: View<&Position>| {}, |o| o.after("move"))?;
/// let registered = registry.build()?;
/// assert_eq!(registered.systems.module_of(Phase::Update, "game/move"), Some(ModuleId::new(0)));
/// # Ok::<(), RuntimeError>(())
/// ```
#[derive(Debug)]
pub struct BuildCx<'a> {
    module: ModuleId,
    name: &'static str,
    registry: &'a mut Registry,
    world: &'a mut World,
}

impl<'a> BuildCx<'a> {
    /// The context of module `name` with id `module`; the app creates it.
    ///
    /// ```
    /// use pragma_runtime_core::pragma_ecs::World;
    /// use pragma_runtime_core::{BuildCx, ModuleId, Registry};
    ///
    /// let (mut registry, mut world) = (Registry::new(), World::new());
    /// let cx = BuildCx::new(ModuleId::new(3), "game", &mut registry, &mut world);
    /// assert_eq!((cx.id(), cx.name()), (ModuleId::new(3), "game"));
    /// ```
    pub fn new(
        module: ModuleId,
        name: &'static str,
        registry: &'a mut Registry,
        world: &'a mut World,
    ) -> Self {
        Self {
            module,
            name,
            registry,
            world,
        }
    }

    /// The module's name.
    ///
    /// ```
    /// # use pragma_runtime_core::pragma_ecs::World;
    /// # use pragma_runtime_core::{BuildCx, ModuleId, Registry};
    /// # let (mut registry, mut world) = (Registry::new(), World::new());
    /// let cx = BuildCx::new(ModuleId::new(0), "game", &mut registry, &mut world);
    /// assert_eq!(cx.name(), "game");
    /// ```
    #[must_use]
    pub fn name(&self) -> &'static str {
        self.name
    }

    /// The module's id.
    ///
    /// ```
    /// # use pragma_runtime_core::pragma_ecs::World;
    /// # use pragma_runtime_core::{BuildCx, ModuleId, Registry};
    /// # let (mut registry, mut world) = (Registry::new(), World::new());
    /// let cx = BuildCx::new(ModuleId::new(1), "game", &mut registry, &mut world);
    /// assert_eq!(cx.id().index(), 1);
    /// ```
    #[must_use]
    pub fn id(&self) -> ModuleId {
        self.module
    }

    /// The world, for resources and initial events. Entities are better spawned at `start`.
    ///
    /// ```
    /// # use pragma_runtime_core::pragma_ecs::World;
    /// # use pragma_runtime_core::{BuildCx, ModuleId, Registry};
    /// # let (mut registry, mut world) = (Registry::new(), World::new());
    /// let mut cx = BuildCx::new(ModuleId::new(0), "game", &mut registry, &mut world);
    /// cx.world().insert_resource(7_u32);
    /// assert!(world.contains_resource::<u32>());
    /// ```
    pub fn world(&mut self) -> &mut World {
        self.world
    }

    /// Adds `system` to `phase` under the name `module/name`, without an explicit order.
    ///
    /// ```
    /// # use pragma_runtime_core::pragma_ecs::World;
    /// # use pragma_runtime_core::{BuildCx, ModuleId, Phase, Registry};
    /// # let (mut registry, mut world) = (Registry::new(), World::new());
    /// let mut cx = BuildCx::new(ModuleId::new(0), "game", &mut registry, &mut world);
    /// cx.add_system(Phase::FixedUpdate, "integrate", || {})?;
    /// # Ok::<(), pragma_runtime_core::RuntimeError>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`RuntimeError::InvalidName`] for an empty name or one with `/`; the errors of
    /// `pragma_ecs` `add_system` (a system that conflicts with itself, out of memory). Ordering
    /// mistakes and names used twice are reported when the app builds its phases
    /// ([`RuntimeError::Schedule`]).
    pub fn add_system<M>(
        &mut self,
        phase: Phase,
        name: &str,
        system: impl IntoSystem<M>,
    ) -> Result<&mut Self, RuntimeError> {
        self.add_system_with(phase, name, system, |order| order)
    }

    /// Adds `system` to `phase` under the name `module/name`, ordered by `order` (see
    /// [`SystemOrder`]).
    ///
    /// ```
    /// # use pragma_runtime_core::pragma_ecs::World;
    /// # use pragma_runtime_core::{BuildCx, ModuleId, Phase, Registry};
    /// # let (mut registry, mut world) = (Registry::new(), World::new());
    /// let mut cx = BuildCx::new(ModuleId::new(0), "game", &mut registry, &mut world);
    /// cx.add_system(Phase::Update, "a", || {})?;
    /// cx.add_system_with(Phase::Update, "b", || {}, |o| o.after("a"))?;
    /// # Ok::<(), pragma_runtime_core::RuntimeError>(())
    /// ```
    ///
    /// # Errors
    ///
    /// As [`add_system`](Self::add_system).
    pub fn add_system_with<M>(
        &mut self,
        phase: Phase,
        name: &str,
        system: impl IntoSystem<M>,
        order: impl FnOnce(SystemOrder) -> SystemOrder,
    ) -> Result<&mut Self, RuntimeError> {
        validate_name(self.name, name)?;
        let full = format!("{}/{name}", self.name);
        let SystemOrder { after, before } = order(SystemOrder::default());
        let module = self.name;
        self.registry
            .builder(phase)
            .add_system_with(full.clone(), system, move |config| {
                let config = after
                    .into_iter()
                    .fold(config, |c, s| c.after(qualify(module, s)));
                before
                    .into_iter()
                    .fold(config, |c, s| c.before(qualify(module, s)))
            })?;
        self.registry.add_system_entry(phase, full, self.module)?;
        Ok(self)
    }

    /// Adds an exclusive step at the end of `phase` under the name `module/name`: it runs after
    /// the phase's sync point, in registration order (DECISIONS #33). In `FixedUpdate` it runs
    /// after every fixed step.
    ///
    /// ```
    /// # use pragma_runtime_core::pragma_ecs::World;
    /// # use pragma_runtime_core::pragma_core::prelude::ThreadPool;
    /// # use pragma_runtime_core::{BuildCx, ModuleId, Phase, Registry};
    /// # let (mut registry, mut world) = (Registry::new(), World::new());
    /// let mut cx = BuildCx::new(ModuleId::new(0), "game", &mut registry, &mut world);
    /// cx.add_exclusive_step(Phase::PostUpdate, "despawn_far", |world: &mut World, _: &ThreadPool| {
    ///     let _ = world;
    ///     Ok(())
    /// })?;
    /// # Ok::<(), pragma_runtime_core::RuntimeError>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`RuntimeError::InvalidName`] for an invalid name or one this module already used for an
    /// exclusive step; out of memory.
    pub fn add_exclusive_step(
        &mut self,
        phase: Phase,
        name: &str,
        step: impl ExclusiveStep,
    ) -> Result<&mut Self, RuntimeError> {
        validate_name(self.name, name)?;
        let full = format!("{}/{name}", self.name);
        self.registry
            .add_step(phase, self.module, self.name, full, Box::new(step))?;
        Ok(self)
    }

    /// Adds a render task under the name `module/name`: it runs in the render stage after
    /// `Extract`, in registration order, and reads only the [`RenderInput`](crate::RenderInput)
    /// (DECISIONS #11).
    ///
    /// ```
    /// # use pragma_runtime_core::pragma_ecs::World;
    /// # use pragma_runtime_core::pragma_core::prelude::ThreadPool;
    /// # use pragma_runtime_core::{BuildCx, ModuleId, Registry, RenderInput, RenderOutcome};
    /// # let (mut registry, mut world) = (Registry::new(), World::new());
    /// let mut cx = BuildCx::new(ModuleId::new(0), "game", &mut registry, &mut world);
    /// cx.add_render_task("present", |_: &ThreadPool, _: &mut RenderInput| Ok(RenderOutcome::Presented))?;
    /// # Ok::<(), pragma_runtime_core::RuntimeError>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`RuntimeError::InvalidName`] for an invalid name or one this module already used for a
    /// render task; out of memory.
    pub fn add_render_task(
        &mut self,
        name: &str,
        task: impl RenderTask,
    ) -> Result<&mut Self, RuntimeError> {
        validate_name(self.name, name)?;
        let full = format!("{}/{name}", self.name);
        self.registry
            .add_render_task(self.module, self.name, full, Box::new(task))?;
        Ok(self)
    }

    /// Declares a render buffer of type `T`: a resource in the world that `Extract` systems
    /// fill, swapped into the [`RenderInput`](crate::RenderInput) after `Extract` (no
    /// allocation). Several modules may declare the same type; it exists once.
    ///
    /// ```
    /// # use pragma_runtime_core::pragma_ecs::World;
    /// # use pragma_runtime_core::{BuildCx, ModuleId, Registry};
    /// #[derive(Default)]
    /// struct DrawList(Vec<u32>);
    /// # let (mut registry, mut world) = (Registry::new(), World::new());
    /// let mut cx = BuildCx::new(ModuleId::new(0), "render", &mut registry, &mut world);
    /// cx.add_render_buffer::<DrawList>()?;
    /// assert!(world.contains_resource::<DrawList>());
    /// # Ok::<(), pragma_runtime_core::RuntimeError>(())
    /// ```
    ///
    /// # Errors
    ///
    /// Out of memory.
    pub fn add_render_buffer<T: Resource + Default>(&mut self) -> Result<&mut Self, RuntimeError> {
        if !self.world.contains_resource::<T>() {
            self.world.insert_resource(T::default());
        }
        self.registry.render_input_mut().add::<T>()?;
        Ok(self)
    }
}

/// The context of [`Module::start`](crate::Module::start): the world, the pool and the executor
/// for acquiring devices, files and initial state.
///
/// ```
/// use pragma_runtime_core::pragma_core::prelude::{AsyncConfig, Executor, PoolConfig, ThreadPool};
/// use pragma_runtime_core::pragma_ecs::World;
/// use pragma_runtime_core::{ModuleId, StartCx};
///
/// let pool = ThreadPool::new(PoolConfig::default().with_workers(1))?;
/// let executor = Executor::new(&pool, AsyncConfig::default())?;
/// let mut world = World::new();
/// let mut cx = StartCx::new(ModuleId::new(0), "game", &mut world, &pool, &executor);
/// cx.world().spawn()?;
/// assert_eq!(cx.pool().workers(), 1);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug)]
pub struct StartCx<'a> {
    module: ModuleId,
    name: &'static str,
    world: &'a mut World,
    pool: &'a ThreadPool,
    executor: &'a Executor,
}

/// The context of [`Module::stop`](crate::Module::stop).
///
/// ```
/// use pragma_runtime_core::pragma_core::prelude::{AsyncConfig, Executor, PoolConfig, ThreadPool};
/// use pragma_runtime_core::pragma_ecs::World;
/// use pragma_runtime_core::{ModuleId, StopCx};
///
/// let pool = ThreadPool::new(PoolConfig::default().with_workers(1))?;
/// let executor = Executor::new(&pool, AsyncConfig::default())?;
/// let mut world = World::new();
/// let mut cx = StopCx::new(ModuleId::new(0), "game", &mut world, &pool, &executor);
/// assert_eq!(cx.name(), "game");
/// let _ = cx.world();
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug)]
pub struct StopCx<'a> {
    module: ModuleId,
    name: &'static str,
    world: &'a mut World,
    pool: &'a ThreadPool,
    executor: &'a Executor,
}

macro_rules! lifecycle_cx {
    ($ty:ident) => {
        impl<'a> $ty<'a> {
            /// The context of module `name` with id `module`; the app creates it.
            ///
            /// ```
            /// # use pragma_runtime_core::pragma_core::prelude::{AsyncConfig, Executor, PoolConfig, ThreadPool};
            /// # use pragma_runtime_core::pragma_ecs::World;
            /// # use pragma_runtime_core::ModuleId;
            #[doc = concat!("use pragma_runtime_core::", stringify!($ty), ";")]
            /// # let pool = ThreadPool::new(PoolConfig::default().with_workers(1))?;
            /// # let executor = Executor::new(&pool, AsyncConfig::default())?;
            /// let mut world = World::new();
            #[doc = concat!("let cx = ", stringify!($ty), "::new(ModuleId::new(2), \"game\", &mut world, &pool, &executor);")]
            /// assert_eq!(cx.id(), ModuleId::new(2));
            /// # Ok::<(), Box<dyn std::error::Error>>(())
            /// ```
            pub fn new(
                module: ModuleId,
                name: &'static str,
                world: &'a mut World,
                pool: &'a ThreadPool,
                executor: &'a Executor,
            ) -> Self {
                Self {
                    module,
                    name,
                    world,
                    pool,
                    executor,
                }
            }

            /// The module's name.
            ///
            /// ```
            /// # use pragma_runtime_core::pragma_core::prelude::{AsyncConfig, Executor, PoolConfig, ThreadPool};
            /// # use pragma_runtime_core::pragma_ecs::World;
            /// # use pragma_runtime_core::ModuleId;
            #[doc = concat!("# use pragma_runtime_core::", stringify!($ty), ";")]
            /// # let pool = ThreadPool::new(PoolConfig::default().with_workers(1))?;
            /// # let executor = Executor::new(&pool, AsyncConfig::default())?;
            /// # let mut world = World::new();
            #[doc = concat!("let cx = ", stringify!($ty), "::new(ModuleId::new(0), \"game\", &mut world, &pool, &executor);")]
            /// assert_eq!(cx.name(), "game");
            /// # Ok::<(), Box<dyn std::error::Error>>(())
            /// ```
            #[must_use]
            pub fn name(&self) -> &'static str {
                self.name
            }

            /// The module's id.
            ///
            /// ```
            /// # use pragma_runtime_core::pragma_core::prelude::{AsyncConfig, Executor, PoolConfig, ThreadPool};
            /// # use pragma_runtime_core::pragma_ecs::World;
            /// # use pragma_runtime_core::ModuleId;
            #[doc = concat!("# use pragma_runtime_core::", stringify!($ty), ";")]
            /// # let pool = ThreadPool::new(PoolConfig::default().with_workers(1))?;
            /// # let executor = Executor::new(&pool, AsyncConfig::default())?;
            /// # let mut world = World::new();
            #[doc = concat!("let cx = ", stringify!($ty), "::new(ModuleId::new(4), \"game\", &mut world, &pool, &executor);")]
            /// assert_eq!(cx.id().index(), 4);
            /// # Ok::<(), Box<dyn std::error::Error>>(())
            /// ```
            #[must_use]
            pub fn id(&self) -> ModuleId {
                self.module
            }

            /// The world.
            ///
            /// ```
            /// # use pragma_runtime_core::pragma_core::prelude::{AsyncConfig, Executor, PoolConfig, ThreadPool};
            /// # use pragma_runtime_core::pragma_ecs::World;
            /// # use pragma_runtime_core::ModuleId;
            #[doc = concat!("# use pragma_runtime_core::", stringify!($ty), ";")]
            /// # let pool = ThreadPool::new(PoolConfig::default().with_workers(1))?;
            /// # let executor = Executor::new(&pool, AsyncConfig::default())?;
            /// # let mut world = World::new();
            #[doc = concat!("let mut cx = ", stringify!($ty), "::new(ModuleId::new(0), \"game\", &mut world, &pool, &executor);")]
            /// cx.world().insert_resource(1_u8);
            /// # Ok::<(), Box<dyn std::error::Error>>(())
            /// ```
            pub fn world(&mut self) -> &mut World {
                self.world
            }

            /// The engine's one thread pool (DECISIONS #2).
            ///
            /// ```
            /// # use pragma_runtime_core::pragma_core::prelude::{AsyncConfig, Executor, PoolConfig, ThreadPool};
            /// # use pragma_runtime_core::pragma_ecs::World;
            /// # use pragma_runtime_core::ModuleId;
            #[doc = concat!("# use pragma_runtime_core::", stringify!($ty), ";")]
            /// # let pool = ThreadPool::new(PoolConfig::default().with_workers(2))?;
            /// # let executor = Executor::new(&pool, AsyncConfig::default())?;
            /// # let mut world = World::new();
            #[doc = concat!("let cx = ", stringify!($ty), "::new(ModuleId::new(0), \"game\", &mut world, &pool, &executor);")]
            /// assert_eq!(cx.pool().workers(), 2);
            /// # Ok::<(), Box<dyn std::error::Error>>(())
            /// ```
            #[must_use]
            pub fn pool(&self) -> &ThreadPool {
                self.pool
            }

            /// The engine's async executor (DECISIONS #2).
            ///
            /// ```
            /// # use pragma_runtime_core::pragma_core::prelude::{AsyncConfig, Executor, PoolConfig, ThreadPool};
            /// # use pragma_runtime_core::pragma_ecs::World;
            /// # use pragma_runtime_core::ModuleId;
            #[doc = concat!("# use pragma_runtime_core::", stringify!($ty), ";")]
            /// # let pool = ThreadPool::new(PoolConfig::default().with_workers(1))?;
            /// # let executor = Executor::new(&pool, AsyncConfig::default())?;
            /// # let mut world = World::new();
            #[doc = concat!("let cx = ", stringify!($ty), "::new(ModuleId::new(0), \"game\", &mut world, &pool, &executor);")]
            /// assert!(cx.executor().is_alive());
            /// # Ok::<(), Box<dyn std::error::Error>>(())
            /// ```
            #[must_use]
            pub fn executor(&self) -> &Executor {
                self.executor
            }
        }
    };
}

lifecycle_cx!(StartCx);
lifecycle_cx!(StopCx);

impl StartCx<'_> {
    /// A stop context over the same world, pool and executor: what a recovery (`stop` then
    /// `start`, M2) passes to `stop`.
    ///
    /// ```
    /// # use pragma_runtime_core::pragma_core::prelude::{AsyncConfig, Executor, PoolConfig, ThreadPool};
    /// # use pragma_runtime_core::pragma_ecs::World;
    /// # use pragma_runtime_core::{ModuleId, StartCx};
    /// # let pool = ThreadPool::new(PoolConfig::default().with_workers(1))?;
    /// # let executor = Executor::new(&pool, AsyncConfig::default())?;
    /// # let mut world = World::new();
    /// let mut cx = StartCx::new(ModuleId::new(0), "game", &mut world, &pool, &executor);
    /// assert_eq!(cx.as_stop().name(), "game");
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn as_stop(&mut self) -> StopCx<'_> {
        StopCx::new(self.module, self.name, self.world, self.pool, self.executor)
    }
}
