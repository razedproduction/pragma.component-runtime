//! The pragma runtime test harness (DECISIONS #26).
//!
//! **Status: E1 of the editor slice** — [`TestApp`]: whole frames on a manual clock with
//! scripted `FrameInput`, world hashes after every frame
//! ([`StableHasher`], [`hash_transforms`]) and the same run compared on several worker counts
//! ([`compare_workers`]). Fault injection (a panicking or failing system, a module that fails
//! to start, a hung phase, an allocation failure) joins with M2 (`docs/fault-tolerance.md` §5).
//!
//! It is a public crate so that games and third-party modules test themselves the way the
//! runtime does.
//!
//! ```
//! use pragma_runtime_test::app::{App, AppConfig};
//! use pragma_runtime_test::transform::{Transform, TransformModule};
//! use pragma_runtime_test::{TestApp, compare_workers, hash_transforms};
//!
//! let histories = compare_workers(&[1, 3], 10, |config| {
//!     let mut builder = App::builder(config)?.module(TransformModule::default())?;
//!     builder.world_mut().spawn_bundle((Transform::from_xyz(1.0, 2.0, 3.0),))?;
//!     Ok(builder)
//! }, hash_transforms)?;
//! assert_eq!(histories.len(), 10); // one hash per frame, equal on 1 and 3 workers
//! # Ok::<(), pragma_runtime_test::TestError>(())
//! ```
#![forbid(unsafe_code)]

use std::fmt;
use std::hash::Hasher;
use std::time::Duration;

use app::core::pragma_ecs::{Entity, Query, Res, World};
use app::core::{FrameInput, Lifecycle, RuntimeError, RuntimeReport};
use app::{App, AppBuilder, AppConfig};
use transform::GlobalTransform;

/// The application (`pragma_runtime_app`).
pub use pragma_runtime_app as app;
/// Scenes (`pragma_runtime_scene`).
pub use pragma_runtime_scene as scene;
/// The transform hierarchy (`pragma_runtime_transform`).
pub use pragma_runtime_transform as transform;

/// An app driven frame by frame on a manual clock: each frame is `delta` long (default
/// 1/60 s, 16 666 667 ns), its [`FrameInput`] is what the test put into [`input`](Self::input)
/// before it.
///
/// ```
/// use std::time::Duration;
/// use pragma_runtime_test::TestApp;
/// use pragma_runtime_test::app::{App, AppConfig};
/// use pragma_runtime_test::app::core::ControlEvent;
///
/// let builder = App::builder(AppConfig::default().with_workers(1))?;
/// let mut test = TestApp::new(builder)?.with_delta(Duration::from_millis(10));
/// test.frames(3)?;
/// test.input().control.push(ControlEvent::SetPaused(true));
/// test.frame()?;
/// assert_eq!(test.frame_count(), 4);
/// assert!(test.report().is_some_and(|r| r.delta.is_zero()));
/// # Ok::<(), pragma_runtime_test::app::core::RuntimeError>(())
/// ```
#[derive(Debug)]
pub struct TestApp {
    app: App,
    input: FrameInput,
    now: Duration,
    delta: Duration,
    frames: u64,
}

impl TestApp {
    /// The default frame length: 1/60 s rounded to a nanosecond.
    pub const DEFAULT_DELTA: Duration = Duration::from_nanos(16_666_667);

    /// Builds and starts the app of `builder`.
    ///
    /// ```
    /// use pragma_runtime_test::TestApp;
    /// use pragma_runtime_test::app::{App, AppConfig};
    /// let test = TestApp::new(App::builder(AppConfig::default().with_workers(1))?)?;
    /// assert_eq!(test.frame_count(), 0);
    /// # Ok::<(), pragma_runtime_test::app::core::RuntimeError>(())
    /// ```
    ///
    /// # Errors
    ///
    /// The errors of [`AppBuilder::build`] and [`App::start`].
    pub fn new(builder: AppBuilder) -> Result<Self, RuntimeError> {
        let mut app = builder.build()?;
        app.start()?;
        Ok(Self {
            app,
            input: FrameInput::new(),
            now: Duration::ZERO,
            delta: Self::DEFAULT_DELTA,
            frames: 0,
        })
    }

    /// Every following frame is `delta` long.
    ///
    /// ```
    /// # use pragma_runtime_test::TestApp;
    /// # use pragma_runtime_test::app::{App, AppConfig};
    /// let test = TestApp::new(App::builder(AppConfig::default().with_workers(1))?)?
    ///     .with_delta(std::time::Duration::from_millis(5));
    /// # let _ = test;
    /// # Ok::<(), pragma_runtime_test::app::core::RuntimeError>(())
    /// ```
    #[must_use]
    pub fn with_delta(mut self, delta: Duration) -> Self {
        self.delta = delta;
        self
    }

    /// The input of the next frame: control events, async results, runner events. Emptied
    /// after every frame.
    ///
    /// ```
    /// # use pragma_runtime_test::TestApp;
    /// # use pragma_runtime_test::app::{App, AppConfig};
    /// let mut test = TestApp::new(App::builder(AppConfig::default().with_workers(1))?)?;
    /// test.input().events.send("clicked")?;
    /// test.frame()?;
    /// assert!(test.input().events.is_empty());
    /// # Ok::<(), pragma_runtime_test::app::core::RuntimeError>(())
    /// ```
    pub fn input(&mut self) -> &mut FrameInput {
        &mut self.input
    }

    /// Runs one frame.
    ///
    /// ```
    /// # use pragma_runtime_test::TestApp;
    /// # use pragma_runtime_test::app::{App, AppConfig};
    /// let mut test = TestApp::new(App::builder(AppConfig::default().with_workers(1))?)?;
    /// test.frame()?;
    /// assert_eq!(test.report().map(|r| r.totals.frames), Some(1));
    /// # Ok::<(), pragma_runtime_test::app::core::RuntimeError>(())
    /// ```
    ///
    /// # Errors
    ///
    /// The errors of [`App::frame`] (an app that is not running).
    pub fn frame(&mut self) -> Result<(), RuntimeError> {
        self.now = self.now.saturating_add(self.delta);
        self.input.now = self.now;
        let result = self.app.frame(&mut self.input);
        self.input.clear();
        self.frames = self.frames.saturating_add(1);
        result
    }

    /// Runs `count` frames.
    ///
    /// ```
    /// # use pragma_runtime_test::TestApp;
    /// # use pragma_runtime_test::app::{App, AppConfig};
    /// let mut test = TestApp::new(App::builder(AppConfig::default().with_workers(1))?)?;
    /// test.frames(5)?;
    /// assert_eq!(test.frame_count(), 5);
    /// # Ok::<(), pragma_runtime_test::app::core::RuntimeError>(())
    /// ```
    ///
    /// # Errors
    ///
    /// As [`frame`](Self::frame).
    pub fn frames(&mut self, count: u64) -> Result<(), RuntimeError> {
        for _ in 0..count {
            self.frame()?;
        }
        Ok(())
    }

    /// Runs `count` frames and returns `hash(world)` after each.
    ///
    /// ```
    /// # use pragma_runtime_test::TestApp;
    /// # use pragma_runtime_test::app::{App, AppConfig};
    /// let mut test = TestApp::new(App::builder(AppConfig::default().with_workers(1))?)?;
    /// let history = test.frames_hashed(3, |world| world.len() as u64)?;
    /// assert_eq!(history, [0, 0, 0]);
    /// # Ok::<(), pragma_runtime_test::app::core::RuntimeError>(())
    /// ```
    ///
    /// # Errors
    ///
    /// As [`frame`](Self::frame); out of memory for the history.
    pub fn frames_hashed(
        &mut self,
        count: u64,
        mut hash: impl FnMut(&World) -> u64,
    ) -> Result<Vec<u64>, RuntimeError> {
        let mut history = Vec::new();
        history
            .try_reserve(usize::try_from(count).unwrap_or(usize::MAX))
            .map_err(|_| RuntimeError::OutOfMemory {
                what: "the hash history",
            })?;
        for _ in 0..count {
            self.frame()?;
            history.push(hash(self.app.world()));
        }
        Ok(history)
    }

    /// Frames run so far.
    ///
    /// ```
    /// # use pragma_runtime_test::TestApp;
    /// # use pragma_runtime_test::app::{App, AppConfig};
    /// let test = TestApp::new(App::builder(AppConfig::default().with_workers(1))?)?;
    /// assert_eq!(test.frame_count(), 0);
    /// # Ok::<(), pragma_runtime_test::app::core::RuntimeError>(())
    /// ```
    #[must_use]
    pub fn frame_count(&self) -> u64 {
        self.frames
    }

    /// The report of the last frame.
    ///
    /// ```
    /// # use pragma_runtime_test::TestApp;
    /// # use pragma_runtime_test::app::{App, AppConfig};
    /// let mut test = TestApp::new(App::builder(AppConfig::default().with_workers(1))?)?;
    /// test.frame()?;
    /// assert!(test.report().is_some_and(|r| r.faults.is_empty()));
    /// # Ok::<(), pragma_runtime_test::app::core::RuntimeError>(())
    /// ```
    #[must_use]
    pub fn report(&self) -> Option<Res<'_, RuntimeReport>> {
        self.app.report()
    }

    /// The app.
    ///
    /// ```
    /// # use pragma_runtime_test::TestApp;
    /// # use pragma_runtime_test::app::{App, AppConfig};
    /// use pragma_runtime_test::app::core::Lifecycle;
    /// let test = TestApp::new(App::builder(AppConfig::default().with_workers(1))?)?;
    /// assert_eq!(test.app().lifecycle(), Lifecycle::Running);
    /// # Ok::<(), pragma_runtime_test::app::core::RuntimeError>(())
    /// ```
    #[must_use]
    pub fn app(&self) -> &App {
        &self.app
    }

    /// The app, mutably.
    ///
    /// ```
    /// # use pragma_runtime_test::TestApp;
    /// # use pragma_runtime_test::app::{App, AppConfig};
    /// let mut test = TestApp::new(App::builder(AppConfig::default().with_workers(1))?)?;
    /// test.app_mut().request_exit();
    /// # Ok::<(), pragma_runtime_test::app::core::RuntimeError>(())
    /// ```
    pub fn app_mut(&mut self) -> &mut App {
        &mut self.app
    }

    /// The world.
    ///
    /// ```
    /// # use pragma_runtime_test::TestApp;
    /// # use pragma_runtime_test::app::{App, AppConfig};
    /// let test = TestApp::new(App::builder(AppConfig::default().with_workers(1))?)?;
    /// assert!(test.world().is_empty());
    /// # Ok::<(), pragma_runtime_test::app::core::RuntimeError>(())
    /// ```
    #[must_use]
    pub fn world(&self) -> &World {
        self.app.world()
    }

    /// The world, mutably (between frames).
    ///
    /// ```
    /// # use pragma_runtime_test::TestApp;
    /// # use pragma_runtime_test::app::{App, AppConfig};
    /// let mut test = TestApp::new(App::builder(AppConfig::default().with_workers(1))?)?;
    /// test.world_mut().spawn()?;
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn world_mut(&mut self) -> &mut World {
        self.app.world_mut()
    }

    /// Stops the app (also done on drop).
    ///
    /// ```
    /// # use pragma_runtime_test::TestApp;
    /// # use pragma_runtime_test::app::{App, AppConfig};
    /// let mut test = TestApp::new(App::builder(AppConfig::default().with_workers(1))?)?;
    /// test.stop()?;
    /// assert!(test.frame().is_err());
    /// # Ok::<(), pragma_runtime_test::app::core::RuntimeError>(())
    /// ```
    ///
    /// # Errors
    ///
    /// The errors of [`App::stop`].
    pub fn stop(&mut self) -> Result<(), RuntimeError> {
        if self.app.lifecycle() == Lifecycle::Stopped {
            return Ok(());
        }
        self.app.stop()
    }
}

/// Why a harness run failed.
///
/// ```
/// use pragma_runtime_test::TestError;
/// let error = TestError::Diverged { frame: 3, workers: (1, 4), hashes: (1, 2) };
/// assert!(error.to_string().contains("frame 3"));
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum TestError {
    /// The app failed.
    Runtime(RuntimeError),
    /// The world hashes of two worker counts differ.
    Diverged {
        /// The first frame (from 0) whose hashes differ.
        frame: u64,
        /// The two worker counts.
        workers: (usize, usize),
        /// Their hashes.
        hashes: (u64, u64),
    },
}

impl fmt::Display for TestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Runtime(error) => write!(f, "{error}"),
            Self::Diverged {
                frame,
                workers,
                hashes,
            } => write!(
                f,
                "the world diverged at frame {frame}: {:016x} on {} workers, {:016x} on {}",
                hashes.0, workers.0, hashes.1, workers.1
            ),
        }
    }
}

impl std::error::Error for TestError {}

impl From<RuntimeError> for TestError {
    fn from(error: RuntimeError) -> Self {
        Self::Runtime(error)
    }
}

/// Runs the same app on every worker count of `workers` for `frames` frames of
/// [`TestApp::DEFAULT_DELTA`] and compares `hash(world)` after every frame (DECISIONS #28).
/// `build` gets an [`AppConfig`] with the worker count set and returns the builder.
///
/// ```
/// use pragma_runtime_test::app::App;
/// use pragma_runtime_test::compare_workers;
///
/// let history = compare_workers(&[1, 2], 5, |config| App::builder(config), |world| world.len() as u64)?;
/// assert_eq!(history, [0; 5]);
/// # Ok::<(), pragma_runtime_test::TestError>(())
/// ```
///
/// # Errors
///
/// [`TestError::Diverged`] at the first frame whose hashes differ; [`TestError::Runtime`] if
/// an app fails to build, start or run.
pub fn compare_workers(
    workers: &[usize],
    frames: u64,
    build: impl Fn(AppConfig) -> Result<AppBuilder, RuntimeError>,
    hash: impl Fn(&World) -> u64,
) -> Result<Vec<u64>, TestError> {
    let mut reference: Option<(usize, Vec<u64>)> = None;
    for &count in workers {
        let builder = build(AppConfig::default().with_workers(count))?;
        let mut test = TestApp::new(builder)?;
        let history = test.frames_hashed(frames, &hash)?;
        test.stop()?;
        match &reference {
            None => reference = Some((count, history)),
            Some((first, expected)) => {
                if let Some((frame, (a, b))) = expected
                    .iter()
                    .zip(&history)
                    .enumerate()
                    .find(|(_, (a, b))| a != b)
                {
                    return Err(TestError::Diverged {
                        frame: u64::try_from(frame).unwrap_or(u64::MAX),
                        workers: (*first, count),
                        hashes: (*a, *b),
                    });
                }
            }
        }
    }
    Ok(reference.map(|(_, history)| history).unwrap_or_default())
}

/// A deterministic 64-bit FNV-1a hasher: the same bytes give the same hash on every platform
/// and run (`std`'s `DefaultHasher` makes no such promise).
///
/// ```
/// use std::hash::Hasher;
/// use pragma_runtime_test::StableHasher;
///
/// let mut a = StableHasher::new();
/// a.write_u32(7);
/// a.write_f32(1.5);
/// let mut b = StableHasher::new();
/// b.write_u32(7);
/// b.write_f32(1.5);
/// assert_eq!(a.finish(), b.finish());
/// assert_ne!(a.finish(), StableHasher::new().finish());
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StableHasher(u64);

impl Default for StableHasher {
    fn default() -> Self {
        Self::new()
    }
}

impl StableHasher {
    const OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0000_0100_0000_01b3;

    /// A hasher in its initial state.
    ///
    /// ```
    /// use std::hash::Hasher;
    /// assert_eq!(pragma_runtime_test::StableHasher::new().finish(), 0xcbf2_9ce4_8422_2325);
    /// ```
    #[must_use]
    pub const fn new() -> Self {
        Self(Self::OFFSET)
    }

    /// Hashes the bits of `value` (so `-0.0` and `0.0` differ, and NaNs hash by payload).
    ///
    /// ```
    /// use std::hash::Hasher;
    /// let mut h = pragma_runtime_test::StableHasher::new();
    /// h.write_f32(0.0);
    /// let zero = h.finish();
    /// let mut h = pragma_runtime_test::StableHasher::new();
    /// h.write_f32(-0.0);
    /// assert_ne!(zero, h.finish());
    /// ```
    pub fn write_f32(&mut self, value: f32) {
        self.write_u32(value.to_bits());
    }
}

impl Hasher for StableHasher {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.0 ^= u64::from(byte);
            self.0 = self.0.wrapping_mul(Self::PRIME);
        }
    }

    fn write_u32(&mut self, value: u32) {
        self.write(&value.to_le_bytes());
    }

    fn write_u64(&mut self, value: u64) {
        self.write(&value.to_le_bytes());
    }
}

/// A hash of every entity's [`GlobalTransform`], in entity order: what propagation computed,
/// bit for bit.
///
/// ```
/// use pragma_runtime_test::app::core::pragma_ecs::World;
/// use pragma_runtime_test::hash_transforms;
/// use pragma_runtime_test::transform::GlobalTransform;
///
/// let mut world = World::new();
/// let empty = hash_transforms(&world);
/// world.spawn_bundle((GlobalTransform::IDENTITY,))?;
/// assert_ne!(hash_transforms(&world), empty);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[must_use]
pub fn hash_transforms(world: &World) -> u64 {
    let mut rows: Vec<(Entity, [f32; 12])> = Vec::new();
    if let Ok(mut query) = Query::<(Entity, &GlobalTransform)>::new()
        && let Ok(iter) = query.iter(world)
    {
        rows.extend(iter.map(|(e, g)| (e, g.affine().to_cols_array())));
    }
    rows.sort_unstable_by_key(|(e, _)| *e);
    let mut hasher = StableHasher::new();
    hasher.write_u64(u64::try_from(rows.len()).unwrap_or(u64::MAX));
    for (entity, cols) in rows {
        hasher.write_u64(entity.to_bits());
        for value in cols {
            hasher.write_f32(value);
        }
    }
    hasher.finish()
}
