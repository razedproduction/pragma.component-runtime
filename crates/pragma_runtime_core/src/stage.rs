//! Exclusive steps (DECISIONS #33) and the render stage (DECISIONS #11, #14).

use std::any::{Any, TypeId};
use std::fmt;
use std::mem;

use pragma_core::jobs::ThreadPool;
use pragma_ecs::{Resource, World};

use crate::error::RuntimeError;

/// Work that needs the whole world: random access by `Entity`, structural changes in bulk
/// (DECISIONS #33).
///
/// Registered by a module at the end of a phase
/// ([`BuildCx::add_exclusive_step`](crate::BuildCx::add_exclusive_step)); runs on the main
/// thread after the phase's sync point, in registration order, with parallel inner loops on the
/// pool. A step that returns an error or panics is a fault of its module; the frame continues.
/// Implemented for every `FnMut(&mut World, &ThreadPool) -> Result<(), RuntimeError> + Send`.
///
/// ```
/// use pragma_runtime_core::ExclusiveStep;
/// use pragma_runtime_core::pragma_core::prelude::{PoolConfig, ThreadPool};
/// use pragma_runtime_core::pragma_ecs::World;
///
/// struct Spawned(u32);
///
/// let mut step = |world: &mut World, _: &ThreadPool| {
///     world.spawn()?;
///     if let Some(spawned) = world.resource_mut::<Spawned>() {
///         spawned.0 += 1;
///     }
///     Ok(())
/// };
/// let mut world = World::new();
/// world.insert_resource(Spawned(0));
/// let pool = ThreadPool::new(PoolConfig::default().with_workers(1))?;
/// ExclusiveStep::run(&mut step, &mut world, &pool)?;
/// assert_eq!(world.resource::<Spawned>().map(|s| s.0), Some(1));
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub trait ExclusiveStep: Send + 'static {
    /// Runs the step over the world.
    ///
    /// ```
    /// # use pragma_runtime_core::ExclusiveStep;
    /// # use pragma_runtime_core::pragma_core::prelude::{PoolConfig, ThreadPool};
    /// # use pragma_runtime_core::pragma_ecs::World;
    /// let mut clear = |world: &mut World, _: &ThreadPool| Ok(drop(world.remove_resource::<u8>()));
    /// # let pool = ThreadPool::new(PoolConfig::default().with_workers(1))?;
    /// clear.run(&mut World::new(), &pool)?;
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Errors
    ///
    /// Whatever the step reports; a fault of its module.
    fn run(&mut self, world: &mut World, pool: &ThreadPool) -> Result<(), RuntimeError>;
}

impl<F> ExclusiveStep for F
where
    F: FnMut(&mut World, &ThreadPool) -> Result<(), RuntimeError> + Send + 'static,
{
    fn run(&mut self, world: &mut World, pool: &ThreadPool) -> Result<(), RuntimeError> {
        self(world, pool)
    }
}

/// What a render task did in a frame.
///
/// ```
/// use pragma_runtime_core::RenderOutcome;
///
/// assert_ne!(RenderOutcome::Presented, RenderOutcome::Skipped);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum RenderOutcome {
    /// It consumed its buffers and produced its output (a presented image, mixed audio).
    Presented,
    /// It had nothing to do this frame (a minimized window, an empty buffer).
    Skipped,
}

/// A task of the render stage: it owns its component (the renderer, the audio engine) and
/// consumes the buffers `Extract` produced, never the world (DECISIONS #11, #14).
///
/// Render tasks run after `Extract`, on the main thread, in registration order (sequential
/// frames; pipelined frames are M7). An error or a panic is a fault of the task's module.
/// Implemented for every
/// `FnMut(&ThreadPool, &mut RenderInput) -> Result<RenderOutcome, RuntimeError> + Send`.
///
/// ```
/// use pragma_runtime_core::{RenderInput, RenderOutcome, RenderTask};
/// use pragma_runtime_core::pragma_core::prelude::{PoolConfig, ThreadPool};
///
/// #[derive(Default)]
/// struct Sprites(Vec<u32>);
///
/// let mut drawn = 0;
/// let mut draw = move |_: &ThreadPool, input: &mut RenderInput| {
///     let Some(sprites) = input.get_mut::<Sprites>() else {
///         return Ok(RenderOutcome::Skipped);
///     };
///     drawn += sprites.0.len();
///     sprites.0.clear(); // keeps the capacity for the next frame
///     Ok(RenderOutcome::Presented)
/// };
/// let pool = ThreadPool::new(PoolConfig::default().with_workers(1))?;
/// let mut input = RenderInput::new();
/// assert_eq!(RenderTask::run(&mut draw, &pool, &mut input)?, RenderOutcome::Skipped);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub trait RenderTask: Send + 'static {
    /// Consumes the frame's buffers.
    ///
    /// ```
    /// # use pragma_runtime_core::{RenderInput, RenderOutcome, RenderTask};
    /// # use pragma_runtime_core::pragma_core::prelude::{PoolConfig, ThreadPool};
    /// let mut idle = |_: &ThreadPool, _: &mut RenderInput| Ok(RenderOutcome::Skipped);
    /// # let pool = ThreadPool::new(PoolConfig::default().with_workers(1))?;
    /// assert_eq!(idle.run(&pool, &mut RenderInput::new())?, RenderOutcome::Skipped);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Errors
    ///
    /// Whatever the task reports; a fault of its module.
    fn run(
        &mut self,
        pool: &ThreadPool,
        input: &mut RenderInput,
    ) -> Result<RenderOutcome, RuntimeError>;
}

impl<F> RenderTask for F
where
    F: FnMut(&ThreadPool, &mut RenderInput) -> Result<RenderOutcome, RuntimeError> + Send + 'static,
{
    fn run(
        &mut self,
        pool: &ThreadPool,
        input: &mut RenderInput,
    ) -> Result<RenderOutcome, RuntimeError> {
        self(pool, input)
    }
}

/// One type-erased render buffer.
trait Slot: Send {
    fn ty(&self) -> TypeId;
    fn exchange(&mut self, world: &mut World) -> bool;
    fn as_any(&self) -> &dyn Any;
    fn as_any_mut(&mut self) -> &mut dyn Any;
}

struct Buffer<T>(T);

impl<T: Resource> Slot for Buffer<T> {
    fn ty(&self) -> TypeId {
        TypeId::of::<T>()
    }

    fn exchange(&mut self, world: &mut World) -> bool {
        match world.resource_mut::<T>() {
            Some(in_world) => {
                mem::swap(in_world, &mut self.0);
                true
            }
            None => false,
        }
    }

    fn as_any(&self) -> &dyn Any {
        &self.0
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        &mut self.0
    }
}

/// The buffers of the render stage: what `Extract` produced, without the world.
///
/// A module declares a buffer type with
/// [`BuildCx::add_render_buffer`](crate::BuildCx::add_render_buffer): the world gets a resource
/// of that type, which `Extract` systems fill, and the render input gets a second value. After
/// `Extract` the runtime swaps the two ([`exchange`](Self::exchange), no allocation), so render
/// tasks read this frame's buffer here while the world holds the one consumed last frame, which
/// `Extract` clears and refills. Buffers keep their capacity from frame to frame.
///
/// ```
/// use pragma_runtime_core::RenderInput;
/// use pragma_runtime_core::pragma_ecs::World;
///
/// #[derive(Default)]
/// struct Lines(Vec<(f32, f32)>);
///
/// let mut world = World::new();
/// world.insert_resource(Lines(vec![(0.0, 1.0)])); // filled by Extract
/// let mut input = RenderInput::new();
/// input.add::<Lines>()?;
/// assert_eq!(input.exchange(&mut world), 0); // every buffer found
/// assert_eq!(input.get::<Lines>().map(|l| l.0.len()), Some(1));
/// assert_eq!(world.resource::<Lines>().map(|l| l.0.len()), Some(0));
/// # Ok::<(), pragma_runtime_core::RuntimeError>(())
/// ```
#[derive(Default)]
pub struct RenderInput {
    buffers: Vec<Box<dyn Slot>>,
}

impl fmt::Debug for RenderInput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RenderInput")
            .field("buffers", &self.buffers.len())
            .finish()
    }
}

impl RenderInput {
    /// An input without buffers.
    ///
    /// ```
    /// assert_eq!(pragma_runtime_core::RenderInput::new().len(), 0);
    /// ```
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a buffer of type `T` (a default value) unless there is one.
    ///
    /// ```
    /// let mut input = pragma_runtime_core::RenderInput::new();
    /// input.add::<Vec<u8>>()?;
    /// input.add::<Vec<u8>>()?; // once per type
    /// assert_eq!(input.len(), 1);
    /// # Ok::<(), pragma_runtime_core::RuntimeError>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`RuntimeError::OutOfMemory`] if the list cannot grow.
    pub fn add<T: Resource + Default>(&mut self) -> Result<(), RuntimeError> {
        if self.contains::<T>() {
            return Ok(());
        }
        self.buffers
            .try_reserve(1)
            .map_err(|_| RuntimeError::OutOfMemory {
                what: "the render buffers",
            })?;
        self.buffers.push(Box::new(Buffer(T::default())));
        Ok(())
    }

    /// Whether there is a buffer of type `T`.
    ///
    /// ```
    /// assert!(!pragma_runtime_core::RenderInput::new().contains::<u8>());
    /// ```
    #[must_use]
    pub fn contains<T: Resource>(&self) -> bool {
        self.buffers.iter().any(|b| b.ty() == TypeId::of::<T>())
    }

    /// The buffer of type `T`.
    ///
    /// ```
    /// let mut input = pragma_runtime_core::RenderInput::new();
    /// input.add::<String>()?;
    /// assert_eq!(input.get::<String>().map(String::len), Some(0));
    /// # Ok::<(), pragma_runtime_core::RuntimeError>(())
    /// ```
    #[must_use]
    pub fn get<T: Resource>(&self) -> Option<&T> {
        self.buffers
            .iter()
            .find(|b| b.ty() == TypeId::of::<T>())
            .and_then(|b| b.as_any().downcast_ref())
    }

    /// The buffer of type `T`, mutably (a render task clears what it consumed).
    ///
    /// ```
    /// let mut input = pragma_runtime_core::RenderInput::new();
    /// input.add::<Vec<u8>>()?;
    /// if let Some(bytes) = input.get_mut::<Vec<u8>>() {
    ///     bytes.push(1);
    /// }
    /// assert_eq!(input.get::<Vec<u8>>().map(Vec::len), Some(1));
    /// # Ok::<(), pragma_runtime_core::RuntimeError>(())
    /// ```
    pub fn get_mut<T: Resource>(&mut self) -> Option<&mut T> {
        self.buffers
            .iter_mut()
            .find(|b| b.ty() == TypeId::of::<T>())
            .and_then(|b| b.as_any_mut().downcast_mut())
    }

    /// The number of buffer types.
    ///
    /// ```
    /// assert!(pragma_runtime_core::RenderInput::new().is_empty());
    /// ```
    #[must_use]
    pub fn len(&self) -> usize {
        self.buffers.len()
    }

    /// Whether there are no buffers.
    ///
    /// ```
    /// assert!(pragma_runtime_core::RenderInput::new().is_empty());
    /// ```
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.buffers.is_empty()
    }

    /// Swaps every buffer with the world's resource of the same type; returns how many the world
    /// no longer has (those are left as they are). Does not allocate.
    ///
    /// ```
    /// use pragma_runtime_core::RenderInput;
    /// use pragma_runtime_core::pragma_ecs::World;
    ///
    /// let mut input = RenderInput::new();
    /// input.add::<u32>()?;
    /// assert_eq!(input.exchange(&mut World::new()), 1); // the world has no `u32`
    /// # Ok::<(), pragma_runtime_core::RuntimeError>(())
    /// ```
    pub fn exchange(&mut self, world: &mut World) -> usize {
        self.buffers
            .iter_mut()
            .map(|b| b.exchange(world))
            .filter(|found| !found)
            .count()
    }
}
