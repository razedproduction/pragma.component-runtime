//! Asynchronous loading and the instantiation step (DECISIONS #52).
//!
//! Parsing and decoding run as blocking tasks of the engine's `pragma_core` executor (no thread
//! of this crate); the parsed scene reaches the world as an `AsyncResult` in the next
//! `FrameInput`, ordered by request id like every async result (DECISIONS #28), and the
//! exclusive [`SceneStep`] instantiates it, so the world changes at one fixed point of the frame
//! and a recorded session replays the same.

use pragma_runtime_core::pragma_core::prelude::{AsyncHandle, Executor, ThreadPool};
use pragma_runtime_core::pragma_ecs::World;
use pragma_runtime_core::{
    AsyncResult, AsyncResults, ExclusiveStep, FrameInput, RequestId, RuntimeError,
};
use pragma_runtime_reflect::TypeRegistry;

use crate::{
    DecodeLimits, LoadMode, Loaded, ParseLimits, PrefabLibrary, SceneData, SceneError, instantiate,
    instantiate_with_prefabs,
};

/// Limits of the [`SceneLoader`].
///
/// ```
/// use pragma_runtime_scene::LoaderConfig;
/// assert_eq!(LoaderConfig::default().max_in_flight(), 8);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LoaderConfig {
    max_in_flight: usize,
    max_source_bytes: usize,
    parse: ParseLimits,
    decode: DecodeLimits,
}

impl Default for LoaderConfig {
    fn default() -> Self {
        Self {
            max_in_flight: 8,
            max_source_bytes: 256 << 20,
            parse: ParseLimits::default(),
            decode: DecodeLimits::default(),
        }
    }
}

impl LoaderConfig {
    /// The most requests parsing at once; more are refused with [`SceneError::LoaderBusy`].
    #[must_use]
    pub const fn max_in_flight(&self) -> usize {
        self.max_in_flight
    }

    /// A different limit of requests in flight.
    #[must_use]
    pub const fn with_max_in_flight(mut self, max: usize) -> Self {
        self.max_in_flight = max;
        self
    }

    /// A different limit of source size in bytes.
    #[must_use]
    pub const fn with_max_source_bytes(mut self, max: usize) -> Self {
        self.max_source_bytes = max;
        self
    }

    /// Different text limits.
    #[must_use]
    pub const fn with_parse_limits(mut self, limits: ParseLimits) -> Self {
        self.parse = limits;
        self
    }

    /// Different binary limits.
    #[must_use]
    pub const fn with_decode_limits(mut self, limits: DecodeLimits) -> Self {
        self.decode = limits;
        self
    }
}

/// The bytes of a scene to load.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum SceneSource {
    /// The text encoding.
    Text(String),
    /// The binary encoding.
    Binary(Vec<u8>),
}

impl SceneSource {
    fn len(&self) -> usize {
        match self {
            Self::Text(t) => t.len(),
            Self::Binary(b) => b.len(),
        }
    }
}

/// What a finished parse delivers through `FrameInput`: take it with
/// `AsyncResults::take::<ParsedScene>(request)`, or let [`SceneStep`] do it.
#[derive(Debug)]
pub struct ParsedScene(pub Result<SceneData, SceneError>);

/// Parses scenes off the main thread, with limits. A resource; the runner calls
/// [`poll`](Self::poll) before each frame.
///
/// ```
/// use pragma_runtime_scene::{LoaderConfig, SceneLoader, SceneSource};
/// use pragma_runtime_scene::app::core::pragma_core::prelude::{AsyncConfig, Executor, PoolConfig, ThreadPool};
/// use pragma_runtime_scene::app::core::FrameInput;
///
/// let pool = ThreadPool::new(PoolConfig::default().with_workers(2))?;
/// let executor = Executor::new(&pool, AsyncConfig::default())?;
/// let mut loader = SceneLoader::new(LoaderConfig::default());
/// let id = loader.request(&executor, SceneSource::Text("pragma-scene 1\n".into()))?;
/// let mut input = FrameInput::new();
/// while input.results.is_empty() {
///     loader.poll(&mut input);
///     std::thread::yield_now();
/// }
/// assert_eq!(input.results[0].request(), id);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug)]
pub struct SceneLoader {
    config: LoaderConfig,
    next: u64,
    in_flight: Vec<(RequestId, AsyncHandle<Result<SceneData, SceneError>>)>,
}

impl Default for SceneLoader {
    fn default() -> Self {
        Self::new(LoaderConfig::default())
    }
}

impl SceneLoader {
    /// A loader with `config`.
    #[must_use]
    pub const fn new(config: LoaderConfig) -> Self {
        Self {
            config,
            next: 1,
            in_flight: Vec::new(),
        }
    }

    /// The requests being parsed.
    #[must_use]
    pub fn in_flight(&self) -> usize {
        self.in_flight.len()
    }

    /// Starts parsing `source` as a blocking task of `executor`; the result comes out of
    /// [`poll`](Self::poll) under the returned id.
    ///
    /// # Errors
    ///
    /// [`SceneError::LoaderBusy`] when [`LoaderConfig::max_in_flight`] requests are running,
    /// [`SceneError::SourceTooLarge`] over the size limit.
    pub fn request(
        &mut self,
        executor: &Executor,
        source: SceneSource,
    ) -> Result<RequestId, SceneError> {
        if self.in_flight.len() >= self.config.max_in_flight {
            return Err(SceneError::LoaderBusy {
                max: self.config.max_in_flight,
            });
        }
        if source.len() > self.config.max_source_bytes {
            return Err(SceneError::SourceTooLarge {
                bytes: source.len(),
                max: self.config.max_source_bytes,
            });
        }
        let id = RequestId::new(self.next);
        self.next = self.next.saturating_add(1);
        let (parse, decode) = (self.config.parse, self.config.decode);
        let handle = executor.unblock(move || match source {
            SceneSource::Text(text) => {
                SceneData::from_text_with(&text, &parse).map_err(SceneError::from)
            }
            SceneSource::Binary(bytes) => {
                SceneData::from_binary_with(&bytes, &decode).map_err(SceneError::from)
            }
        });
        self.in_flight.push((id, handle));
        Ok(id)
    }

    /// Moves the finished requests into `input.results` as [`ParsedScene`]s, in request order;
    /// returns how many. Never blocks.
    pub fn poll(&mut self, input: &mut FrameInput) -> usize {
        let mut done = 0_usize;
        let mut index = 0_usize;
        while index < self.in_flight.len() {
            let ready = self
                .in_flight
                .get_mut(index)
                .and_then(|(_, handle)| handle.poll_ready());
            match ready {
                Some(result) => {
                    let (id, _) = self.in_flight.remove(index);
                    let result =
                        result.unwrap_or_else(|e| Err(SceneError::LoaderFailed(e.to_string())));
                    input
                        .results
                        .push(AsyncResult::new(id, ParsedScene(result)));
                    done = done.saturating_add(1);
                }
                None => index = index.saturating_add(1),
            }
        }
        done
    }
}

enum Pending {
    /// Waiting for the loader's result.
    Parsed(RequestId, LoadMode),
    /// Data to instantiate at the next step.
    Direct(RequestId, Box<SceneData>, LoadMode),
}

/// The scenes waiting to enter the world and the outcomes: a resource.
///
/// ```
/// use pragma_runtime_scene::{LoadMode, SceneData, SceneQueue};
/// let mut queue = SceneQueue::default();
/// let id = queue.enqueue(SceneData::new(), LoadMode::Add);
/// assert_eq!(queue.pending(), 1);
/// # let _ = id;
/// ```
#[derive(Default)]
pub struct SceneQueue {
    pending: Vec<Pending>,
    done: Vec<(RequestId, Result<Loaded, SceneError>)>,
    next_direct: u64,
}

impl std::fmt::Debug for SceneQueue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SceneQueue")
            .field("pending", &self.pending.len())
            .field("done", &self.done.len())
            .finish()
    }
}

/// Request ids of directly enqueued scenes start here, above any the loader hands out.
const DIRECT_BASE: u64 = 1 << 63;

impl SceneQueue {
    /// Waits for the loader's result of `request`; [`SceneStep`] instantiates it when it
    /// arrives.
    pub fn expect(&mut self, request: RequestId, mode: LoadMode) {
        self.pending.push(Pending::Parsed(request, mode));
    }

    /// Queues a scene already in memory; it is instantiated by the next step. The id is
    /// in the upper half of the id space.
    pub fn enqueue(&mut self, scene: SceneData, mode: LoadMode) -> RequestId {
        let id = RequestId::new(DIRECT_BASE.saturating_add(self.next_direct));
        self.next_direct = self.next_direct.saturating_add(1);
        self.pending
            .push(Pending::Direct(id, Box::new(scene), mode));
        id
    }

    /// The requests not yet instantiated.
    #[must_use]
    pub fn pending(&self) -> usize {
        self.pending.len()
    }

    /// The outcomes since the last call, in the order they happened.
    pub fn take_done(&mut self) -> Vec<(RequestId, Result<Loaded, SceneError>)> {
        std::mem::take(&mut self.done)
    }
}

/// The exclusive step that instantiates queued scenes (registered by
/// [`SceneModule`](crate::SceneModule) in `PreUpdate`): prefab instances are expanded with the
/// world's [`PrefabLibrary`] resource if there is one. A failed request is an outcome in
/// [`SceneQueue::take_done`], not a fault of the step.
#[derive(Debug, Default)]
pub struct SceneStep;

impl ExclusiveStep for SceneStep {
    fn run(&mut self, world: &mut World, _pool: &ThreadPool) -> Result<(), RuntimeError> {
        let Some(mut queue) = world.remove_resource::<SceneQueue>() else {
            return Ok(());
        };
        let types = TypeRegistry::from_world(world);
        let library = world.remove_resource::<PrefabLibrary>();
        let pending = std::mem::take(&mut queue.pending);
        let mut waiting = Vec::new();
        for item in pending {
            let (id, mode, scene) = match item {
                Pending::Direct(id, scene, mode) => (id, mode, Ok(*scene)),
                Pending::Parsed(id, mode) => {
                    let parsed = world
                        .resource_mut::<AsyncResults>()
                        .and_then(|results| results.take::<ParsedScene>(id));
                    match parsed {
                        Some(ParsedScene(result)) => (id, mode, result),
                        None => {
                            waiting.push(Pending::Parsed(id, mode));
                            continue;
                        }
                    }
                }
            };
            let outcome = scene.and_then(|scene| match &library {
                Some(lib) => instantiate_with_prefabs(world, &types, lib, &scene, mode),
                None => instantiate(world, &types, &scene, mode),
            });
            queue.done.push((id, outcome));
        }
        queue.pending = waiting;
        if let Some(library) = library {
            world.insert_resource(library);
        }
        world.insert_resource(queue);
        Ok(())
    }
}
