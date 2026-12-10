//! The configuration of an app.

use crate::core::TimeConfig;
use crate::core::pragma_core::jobs::PoolConfig;
use crate::core::pragma_core::tasks::AsyncConfig;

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
