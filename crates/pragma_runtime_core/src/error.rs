//! The error type of the runtime.

use std::fmt;

use pragma_core::base::BaseError;
use pragma_core::tasks::AsyncError;
use pragma_ecs::EcsError;

use crate::phase::Phase;

/// A module callback, named in the errors of a module that failed or panicked in it.
///
/// ```
/// use pragma_runtime_core::Callback;
///
/// assert_eq!(Callback::Start.to_string(), "start");
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Callback {
    /// [`Module::build`](crate::Module::build): registration.
    Build,
    /// [`Module::start`](crate::Module::start): acquisition.
    Start,
    /// [`Module::stop`](crate::Module::stop): release.
    Stop,
    /// [`Module::name`](crate::Module::name), [`Module::dependencies`](crate::Module::dependencies)
    /// or [`Module::criticality`](crate::Module::criticality), read once when the app is built.
    Describe,
}

impl Callback {
    /// The callback's name, as in the trait.
    ///
    /// ```
    /// use pragma_runtime_core::Callback;
    ///
    /// assert_eq!(Callback::Build.name(), "build");
    /// ```
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Build => "build",
            Self::Start => "start",
            Self::Stop => "stop",
            Self::Describe => "describe",
        }
    }
}

impl fmt::Display for Callback {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// Where an app is in its lifecycle (DECISIONS #10), named in
/// [`RuntimeError::InvalidState`].
///
/// ```
/// use pragma_runtime_core::Lifecycle;
///
/// assert_eq!(Lifecycle::Running.to_string(), "running");
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Lifecycle {
    /// Every module is built and every phase schedule validated; nothing is acquired yet.
    Built,
    /// Started: frames can run.
    Running,
    /// Started, but in the background (minimized, unfocused, an OS suspend): frames still run,
    /// without the render stage; the simulation pauses or runs by the app's suspend policy
    /// (`docs/architecture.md` §3.1). Entered and left through `ControlEvent::Suspend` /
    /// `ControlEvent::Resume`.
    Suspended,
    /// Stopped (in order, or after an essential module failed to start); final.
    Stopped,
}

impl fmt::Display for Lifecycle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Built => "built",
            Self::Running => "running",
            Self::Suspended => "suspended",
            Self::Stopped => "stopped",
        })
    }
}

/// Every failure of the runtime.
///
/// Nothing in the runtime panics: a failure is a value of this type, returned from the call that
/// observed it, or a fault recorded in the frame's
/// [`RuntimeReport`](crate::RuntimeReport) (`docs/fault-tolerance.md`). The enum is
/// `#[non_exhaustive]`: it gains variants as the supervisor, scenes and settings land (roadmap
/// M2–M5), so match it with a wildcard arm.
///
/// The module graph is checked in a fixed order, so a configuration with several mistakes
/// always reports the same one: [`InvalidName`](Self::InvalidName) →
/// [`DuplicateModule`](Self::DuplicateModule) → [`MissingDependency`](Self::MissingDependency) →
/// [`DependencyCycle`](Self::DependencyCycle) (DECISIONS #9).
///
/// ```
/// use pragma_runtime_core::RuntimeError;
/// use pragma_runtime_core::pragma_core::base::HandlePool;
///
/// // Errors of pragma_core's primitives convert with `?`; a stale handle is one of them.
/// fn stale() -> Result<(), RuntimeError> {
///     let mut pool = HandlePool::new();
///     let id = pool.insert("module")?;
///     pool.remove(id)?;
///     pool.remove(id)?; // the second removal names a stale handle
///     Ok(())
/// }
/// let error = stale().unwrap_err();
/// assert!(error.is_stale_id());
/// assert!(!error.is_out_of_memory());
/// ```
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum RuntimeError {
    /// A primitive of pragma_core failed: a stale handle, an exhausted pool, out of memory.
    #[error(transparent)]
    Base(#[from] BaseError),
    /// The ECS failed: a system that failed or panicked, a command that could not be applied.
    /// The world and the schedule stay usable.
    #[error(transparent)]
    Ecs(#[from] EcsError),
    /// The executor failed: it could not be created, or a task was cancelled or panicked.
    #[error(transparent)]
    Async(#[from] AsyncError),
    /// An allocation of the runtime's own failed (a registry or report list could not grow); the
    /// operation that needed it was not applied.
    #[error("out of memory growing {what}")]
    OutOfMemory {
        /// What could not grow.
        what: &'static str,
    },
    /// The thread pool could not start (an invalid [`PoolConfig`] or a thread the OS refused).
    ///
    /// [`PoolConfig`]: pragma_core::jobs::PoolConfig
    #[error("the thread pool could not start: {message}")]
    Pool {
        /// What pragma_core reported.
        message: String,
    },
    /// A configuration value is out of its range (a zero fixed step, `max_steps_per_frame` of 0).
    #[error("invalid configuration: {reason}")]
    InvalidConfig {
        /// What is wrong.
        reason: &'static str,
    },
    /// A module, system, exclusive step or render task name is empty or contains `/`.
    #[error("invalid name `{name}` in module `{module}`: {reason}")]
    InvalidName {
        /// The module that used the name.
        module: &'static str,
        /// The name.
        name: String,
        /// What is wrong with it.
        reason: &'static str,
    },
    /// Two modules have the same name.
    #[error("module `{module}` is registered more than once")]
    DuplicateModule {
        /// The name.
        module: &'static str,
    },
    /// A module requires a module that is not registered.
    #[error("module `{module}` requires `{dependency}`, which is not registered")]
    MissingDependency {
        /// The module that declared the dependency.
        module: &'static str,
        /// The missing module.
        dependency: &'static str,
    },
    /// Modules depend on each other in a cycle; `modules` lists it, each depending on the next
    /// and the last on the first.
    #[error("modules depend on each other in a cycle: {}", .modules.join(" -> "))]
    DependencyCycle {
        /// The cycle.
        modules: Vec<&'static str>,
    },
    /// A phase schedule does not build: two systems conflict without an order
    /// ([`EcsError::AmbiguousOrder`]), an order names an unknown system, a name is used twice.
    #[error("phase {phase}: {source}")]
    Schedule {
        /// The phase.
        phase: Phase,
        /// What pragma_ecs reported.
        #[source]
        source: EcsError,
    },
    /// A module callback returned an error.
    #[error("module `{module}` failed in `{callback}`: {source}")]
    ModuleFailed {
        /// The module.
        module: &'static str,
        /// The callback.
        callback: Callback,
        /// The error it returned.
        #[source]
        source: Box<RuntimeError>,
    },
    /// A module callback panicked; the panic was caught.
    #[error("module `{module}` panicked in `{callback}`: {message}")]
    ModulePanicked {
        /// The module.
        module: &'static str,
        /// The callback.
        callback: Callback,
        /// The panic message.
        message: String,
    },
    /// An exclusive step or a render task panicked; the panic was caught.
    #[error("`{name}` panicked: {message}")]
    Panicked {
        /// The full name of the step or task (`"module/name"`).
        name: String,
        /// The panic message.
        message: String,
    },
    /// An operation was called in a lifecycle state that does not allow it (a frame before
    /// `start`, `start` twice).
    #[error("`{operation}` is not allowed while the app is {state}")]
    InvalidState {
        /// The operation.
        operation: &'static str,
        /// The app's state.
        state: Lifecycle,
    },
    /// A module's own failure, described by a message
    /// ([`RuntimeError::custom`]).
    #[error("{message}")]
    Custom {
        /// The description.
        message: String,
    },
}

impl RuntimeError {
    /// A module's own failure with a message, for errors that have no variant of their own.
    ///
    /// ```
    /// use pragma_runtime_core::RuntimeError;
    ///
    /// let error = RuntimeError::custom("the save directory is read-only");
    /// assert_eq!(error.to_string(), "the save directory is read-only");
    /// ```
    #[must_use]
    pub fn custom(message: impl fmt::Display) -> Self {
        Self::Custom {
            message: message.to_string(),
        }
    }

    /// Whether an allocation failed. The runtime stays usable: the operation that needed the
    /// memory is not applied, and the supervisor decides what degrades (`docs/fault-tolerance.md`).
    ///
    /// ```
    /// use pragma_runtime_core::RuntimeError;
    /// use pragma_runtime_core::pragma_core::base::BaseError;
    ///
    /// assert!(!RuntimeError::from(BaseError::CapacityExhausted).is_out_of_memory());
    /// ```
    #[must_use]
    pub fn is_out_of_memory(&self) -> bool {
        match self {
            Self::Base(BaseError::OutOfMemory { .. })
            | Self::Ecs(EcsError::OutOfMemory { .. })
            | Self::OutOfMemory { .. } => true,
            Self::ModuleFailed { source, .. } => source.is_out_of_memory(),
            _ => false,
        }
    }

    /// Whether an id named something that no longer exists (a removed module, entity or asset).
    ///
    /// ```
    /// use pragma_runtime_core::RuntimeError;
    ///
    /// assert!(!RuntimeError::custom("x").is_stale_id());
    /// ```
    #[must_use]
    pub fn is_stale_id(&self) -> bool {
        matches!(self, Self::Base(BaseError::StaleHandle { .. }))
    }
}

impl From<pragma_core::jobs::JobsError> for RuntimeError {
    fn from(error: pragma_core::jobs::JobsError) -> Self {
        Self::Pool {
            message: error.to_string(),
        }
    }
}
