//! The configuration of an app.

use crate::core::pragma_core::jobs::PoolConfig;
use crate::core::pragma_core::tasks::AsyncConfig;
use crate::core::{DataDir, TimeConfig};

/// What [`App::builder`](crate::App::builder) creates the engine from: the thread pool and the
/// executor (the runtime is the one place that creates them, DECISIONS #2), and the time
/// settings.
///
/// ```
/// use pragma_runtime_app::AppConfig;
/// use pragma_runtime_app::core::pragma_core::prelude::PoolConfig;
///
/// let config = AppConfig::default().with_pool(PoolConfig::default().with_workers(2));
/// assert_eq!(config.pool().workers(), 2);
/// ```
#[derive(Debug, Clone, Default)]
pub struct AppConfig {
    pool: PoolConfig,
    executor: AsyncConfig,
    time: TimeConfig,
    suspend: SuspendPolicy,
    data_dir: DataDir,
}

/// What the simulation does while the app is suspended (`docs/architecture.md` §3.1): the
/// render stage never runs then.
///
/// ```
/// use pragma_runtime_app::{AppConfig, SuspendPolicy};
///
/// assert_eq!(AppConfig::default().suspend(), SuspendPolicy::Pause);
/// let server_like = AppConfig::default().with_suspend(SuspendPolicy::Run);
/// assert_eq!(server_like.suspend(), SuspendPolicy::Run);
/// ```
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum SuspendPolicy {
    /// Virtual time stands still: no fixed steps, a zero `delta` (the default). Phases still
    /// run, so the runner's events are handled.
    #[default]
    Pause,
    /// The simulation goes on at whatever rate the runner calls frames (pacing is M5).
    Run,
}

impl AppConfig {
    /// The pool configuration (default: cores − 1 workers; the main thread runs tasks too).
    ///
    /// ```
    /// use pragma_runtime_app::AppConfig;
    /// use pragma_runtime_app::core::pragma_core::prelude::PoolConfig;
    ///
    /// let config = AppConfig::default().with_pool(PoolConfig::default().with_workers(1));
    /// assert_eq!(config.pool().workers(), 1);
    /// ```
    #[must_use]
    pub fn with_pool(mut self, pool: PoolConfig) -> Self {
        self.pool = pool;
        self
    }

    /// The number of pool workers: a shortcut for [`with_pool`](Self::with_pool).
    ///
    /// ```
    /// assert_eq!(pragma_runtime_app::AppConfig::default().with_workers(3).pool().workers(), 3);
    /// ```
    #[must_use]
    pub fn with_workers(mut self, workers: usize) -> Self {
        self.pool = self.pool.with_workers(workers);
        self
    }

    /// The executor configuration (async tasks and the blocking pool).
    ///
    /// ```
    /// use pragma_runtime_app::AppConfig;
    /// use pragma_runtime_app::core::pragma_core::prelude::AsyncConfig;
    ///
    /// let config = AppConfig::default().with_executor(AsyncConfig::default().with_blocking_threads(2));
    /// assert_eq!(config.executor().blocking_threads(), 2);
    /// ```
    #[must_use]
    pub fn with_executor(mut self, executor: AsyncConfig) -> Self {
        self.executor = executor;
        self
    }

    /// The time settings: the fixed step, its overrun policy, `max_delta` (DECISIONS #12, #13).
    ///
    /// ```
    /// use std::time::Duration;
    /// use pragma_runtime_app::AppConfig;
    /// use pragma_runtime_app::core::TimeConfig;
    ///
    /// let config = AppConfig::default()
    ///     .with_time(TimeConfig::default().with_fixed_dt(Duration::from_millis(10)));
    /// assert_eq!(config.time().fixed_dt(), Duration::from_millis(10));
    /// ```
    #[must_use]
    pub fn with_time(mut self, time: TimeConfig) -> Self {
        self.time = time;
        self
    }

    /// What the simulation does while suspended (default [`SuspendPolicy::Pause`]).
    ///
    /// ```
    /// use pragma_runtime_app::{AppConfig, SuspendPolicy};
    /// let _ = AppConfig::default().with_suspend(SuspendPolicy::Run);
    /// ```
    #[must_use]
    pub fn with_suspend(mut self, suspend: SuspendPolicy) -> Self {
        self.suspend = suspend;
        self
    }

    /// The suspend policy.
    ///
    /// ```
    /// use pragma_runtime_app::{AppConfig, SuspendPolicy};
    /// assert_eq!(AppConfig::default().suspend(), SuspendPolicy::Pause);
    /// ```
    #[must_use]
    pub fn suspend(&self) -> SuspendPolicy {
        self.suspend
    }

    /// Where the app keeps its files (default `./data`); a runner may replace it before the
    /// app starts ([`Runner::data_dir`](crate::Runner::data_dir)).
    ///
    /// ```
    /// use std::path::Path;
    /// use pragma_runtime_app::AppConfig;
    /// let config = AppConfig::default().with_data_dir("saves");
    /// assert_eq!(config.data_dir(), Path::new("saves"));
    /// ```
    #[must_use]
    pub fn with_data_dir(mut self, dir: impl Into<std::path::PathBuf>) -> Self {
        self.data_dir = DataDir::new(dir);
        self
    }

    /// The data directory.
    ///
    /// ```
    /// use std::path::Path;
    /// assert_eq!(pragma_runtime_app::AppConfig::default().data_dir(), Path::new("./data"));
    /// ```
    #[must_use]
    pub fn data_dir(&self) -> &std::path::Path {
        self.data_dir.path()
    }

    pub(crate) fn set_data_dir(&mut self, dir: DataDir) {
        self.data_dir = dir;
    }

    /// The time settings.
    ///
    /// ```
    /// assert_eq!(pragma_runtime_app::AppConfig::default().time().max_steps_per_frame(), 4);
    /// ```
    #[must_use]
    pub fn time(&self) -> &TimeConfig {
        &self.time
    }

    /// The pool configuration.
    ///
    /// ```
    /// let _ = pragma_runtime_app::AppConfig::default().pool().workers();
    /// ```
    #[must_use]
    pub fn pool(&self) -> &PoolConfig {
        &self.pool
    }

    /// The executor configuration.
    ///
    /// ```
    /// let _ = pragma_runtime_app::AppConfig::default().executor().blocking_threads();
    /// ```
    #[must_use]
    pub fn executor(&self) -> &AsyncConfig {
        &self.executor
    }
}
