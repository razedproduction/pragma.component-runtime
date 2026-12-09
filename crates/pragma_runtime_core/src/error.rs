//! The error type of the runtime.

use pragma_core::base::BaseError;
use pragma_ecs::EcsError;

/// Every failure of the runtime.
///
/// Nothing in the runtime panics: a failure is a value of this type, returned from the call that
/// observed it, or a fault handled by the supervisor and recorded in the frame report
/// (`docs/fault-tolerance.md`). The enum is `#[non_exhaustive]`: it gains variants as the module
/// graph, the frame loop, scenes and settings land (roadmap M1–M5), so match it with a wildcard
/// arm.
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
    /// The ECS failed: a schedule that does not build, a system that failed or panicked, a
    /// command that could not be applied. The world and the schedule stay usable.
    #[error(transparent)]
    Ecs(#[from] EcsError),
}

impl RuntimeError {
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
        matches!(
            self,
            Self::Base(BaseError::OutOfMemory { .. }) | Self::Ecs(EcsError::OutOfMemory { .. })
        )
    }

    /// Whether an id named something that no longer exists (a removed module, entity or asset).
    #[must_use]
    pub fn is_stale_id(&self) -> bool {
        matches!(self, Self::Base(BaseError::StaleHandle { .. }))
    }
}
