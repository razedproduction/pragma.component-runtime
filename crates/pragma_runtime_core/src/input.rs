//! `FrameInput`: everything that enters a frame from outside (DECISIONS #28).

use std::any::Any;
use std::fmt;
use std::time::Duration;

/// The id of an asynchronous request (a load, a parse), allocated by whoever made the request.
/// Results that complete in the same frame are applied in the order of their ids (DECISIONS
/// #28), so a slow request never holds back later ones and the order does not depend on which
/// finished first.
///
/// ```
/// use pragma_runtime_core::RequestId;
///
/// assert!(RequestId::new(1) < RequestId::new(2));
/// assert_eq!(RequestId::new(7).get(), 7);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RequestId(u64);

impl RequestId {
    /// The id `id`.
    ///
    /// ```
    /// assert_eq!(pragma_runtime_core::RequestId::new(3).get(), 3);
    /// ```
    #[must_use]
    pub const fn new(id: u64) -> Self {
        Self(id)
    }

    /// The number.
    ///
    /// ```
    /// assert_eq!(pragma_runtime_core::RequestId::new(0).get(), 0);
    /// ```
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }
}

/// A completed asynchronous request: its id and its value (any type; often a `Result`).
///
/// ```
/// use pragma_runtime_core::{AsyncResult, RequestId};
///
/// let result = AsyncResult::new(RequestId::new(4), String::from("level.ron"));
/// assert!(result.is::<String>());
/// assert_eq!(result.downcast::<String>().ok().as_deref(), Some("level.ron"));
/// ```
pub struct AsyncResult {
    request: RequestId,
    value: Box<dyn Any + Send + Sync>,
}

impl fmt::Debug for AsyncResult {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AsyncResult")
            .field("request", &self.request)
            .finish_non_exhaustive()
    }
}

impl AsyncResult {
    /// The result `value` of request `request`.
    ///
    /// ```
    /// use pragma_runtime_core::{AsyncResult, RequestId};
    /// let _ = AsyncResult::new(RequestId::new(1), 42_u32);
    /// ```
    pub fn new<T: Any + Send + Sync>(request: RequestId, value: T) -> Self {
        Self {
            request,
            value: Box::new(value),
        }
    }

    /// The request's id.
    ///
    /// ```
    /// use pragma_runtime_core::{AsyncResult, RequestId};
    /// assert_eq!(AsyncResult::new(RequestId::new(9), ()).request(), RequestId::new(9));
    /// ```
    #[must_use]
    pub fn request(&self) -> RequestId {
        self.request
    }

    /// Whether the value is a `T`.
    ///
    /// ```
    /// use pragma_runtime_core::{AsyncResult, RequestId};
    /// assert!(!AsyncResult::new(RequestId::new(1), 1_u8).is::<u16>());
    /// ```
    #[must_use]
    pub fn is<T: Any>(&self) -> bool {
        self.value.is::<T>()
    }

    /// The value as a `T`, or the result back if it is another type.
    ///
    /// ```
    /// use pragma_runtime_core::{AsyncResult, RequestId};
    /// assert_eq!(AsyncResult::new(RequestId::new(1), 5_i32).downcast::<i32>().ok(), Some(5));
    /// ```
    ///
    /// # Errors
    ///
    /// The result itself if its value is not a `T`.
    pub fn downcast<T: Any>(self) -> Result<T, Self> {
        let Self { request, value } = self;
        value
            .downcast::<T>()
            .map(|v| *v)
            .map_err(|value| Self { request, value })
    }
}

/// A decision taken outside the frame that the frame must apply: recorded with the frame so a
/// replay reproduces it (DECISIONS #28). M2 adds the supervisor's machine-local decisions.
///
/// ```
/// use pragma_runtime_core::{ControlEvent, FrameInput};
///
/// let mut input = FrameInput::new();
/// input.control.push(ControlEvent::SetPaused(true));
/// input.control.push(ControlEvent::Exit); // the window was closed
/// ```
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub enum ControlEvent {
    /// End the app after this frame (a window closed, a server told to stop).
    Exit,
    /// Set [`TimeControl::scale`](crate::TimeControl::scale) from this frame on.
    SetTimeScale(f64),
    /// Set [`TimeControl::paused`](crate::TimeControl::paused) from this frame on.
    SetPaused(bool),
}

/// Everything that enters a frame from outside, as plain data: the clock's reading, control
/// events and completed asynchronous results (`docs/architecture.md` §5, §13, DECISIONS #28).
/// A frame is a function of the world and its `FrameInput`; recording the inputs records the
/// session (M4).
///
/// A runner keeps one `FrameInput`, refills it before every frame and passes it to the app,
/// which takes the control events and results out (keeping the vectors' capacity), so a steady
/// stream of frames allocates nothing.
///
/// ```
/// use std::time::Duration;
/// use pragma_runtime_core::{AsyncResult, FrameInput, RequestId};
///
/// let mut input = FrameInput::at(Duration::from_millis(16));
/// input.results.push(AsyncResult::new(RequestId::new(1), "texture"));
/// assert_eq!(input.results.len(), 1);
/// input.clear();
/// assert!(input.results.is_empty() && input.control.is_empty());
/// ```
#[derive(Debug, Default)]
#[non_exhaustive]
pub struct FrameInput {
    /// The clock's reading for this frame ([`Clock::now`](crate::Clock::now)); the frame's real
    /// delta is the difference to the previous frame's reading.
    pub now: Duration,
    /// Control events, applied at the start of the frame in this order.
    pub control: Vec<ControlEvent>,
    /// Completed asynchronous results, made available to the frame's systems in the order of
    /// their request ids ([`AsyncResults`]).
    pub results: Vec<AsyncResult>,
}

impl FrameInput {
    /// An empty input at time zero.
    ///
    /// ```
    /// assert_eq!(pragma_runtime_core::FrameInput::new().now.as_nanos(), 0);
    /// ```
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// An empty input at time `now`.
    ///
    /// ```
    /// use std::time::Duration;
    /// assert_eq!(pragma_runtime_core::FrameInput::at(Duration::from_secs(1)).now.as_secs(), 1);
    /// ```
    #[must_use]
    pub fn at(now: Duration) -> Self {
        Self {
            now,
            ..Self::default()
        }
    }

    /// Empties the events and results, keeping their capacity; `now` is kept.
    ///
    /// ```
    /// use pragma_runtime_core::{ControlEvent, FrameInput};
    ///
    /// let mut input = FrameInput::new();
    /// input.control.push(ControlEvent::Exit);
    /// input.clear();
    /// assert!(input.control.is_empty());
    /// ```
    pub fn clear(&mut self) {
        self.control.clear();
        self.results.clear();
    }
}

/// The asynchronous results of the current frame: a world resource, filled at the start of the
/// frame from [`FrameInput::results`] in the order of their request ids. A system takes the
/// results it requested ([`take`](Self::take)); results nobody took are dropped at the start of
/// the next frame and counted in the report.
///
/// ```
/// use pragma_runtime_core::{AsyncResult, AsyncResults, RequestId};
///
/// let mut incoming = vec![
///     AsyncResult::new(RequestId::new(8), "late request"),
///     AsyncResult::new(RequestId::new(3), "early request"),
/// ];
/// let mut results = AsyncResults::default();
/// assert_eq!(results.receive(&mut incoming), 0);
/// assert!(incoming.is_empty());
/// let order: Vec<u64> = results.requests().map(|r| r.get()).collect();
/// assert_eq!(order, [3, 8]); // by request id, not by completion
/// assert_eq!(results.take::<&str>(RequestId::new(8)), Some("late request"));
/// assert_eq!(results.len(), 1);
/// ```
#[derive(Debug, Default)]
pub struct AsyncResults {
    results: Vec<AsyncResult>,
}

impl AsyncResults {
    /// Replaces the results with `incoming` (left empty, with the old vector's capacity),
    /// ordered by request id (stable, so equal ids keep their order; no allocation). Returns the
    /// number of previous results nobody took, which are dropped.
    ///
    /// ```
    /// use pragma_runtime_core::{AsyncResult, AsyncResults, RequestId};
    ///
    /// let mut results = AsyncResults::default();
    /// results.receive(&mut vec![AsyncResult::new(RequestId::new(1), ())]);
    /// assert_eq!(results.receive(&mut Vec::new()), 1); // the first one was never taken
    /// ```
    pub fn receive(&mut self, incoming: &mut Vec<AsyncResult>) -> usize {
        let unclaimed = self.results.len();
        self.results.clear();
        std::mem::swap(&mut self.results, incoming);
        // Insertion sort: stable, in place, and the lists are short.
        for i in 1..self.results.len() {
            let mut j = i;
            while j > 0 {
                let before = j.saturating_sub(1);
                let out_of_order = match (self.results.get(before), self.results.get(j)) {
                    (Some(a), Some(b)) => a.request > b.request,
                    _ => false,
                };
                if !out_of_order {
                    break;
                }
                self.results.swap(before, j);
                j = before;
            }
        }
        unclaimed
    }

    /// Takes the result of `request` if it is here and is a `T`.
    ///
    /// ```
    /// use pragma_runtime_core::{AsyncResult, AsyncResults, RequestId};
    ///
    /// let mut results = AsyncResults::default();
    /// results.receive(&mut vec![AsyncResult::new(RequestId::new(1), 10_u32)]);
    /// assert_eq!(results.take::<u64>(RequestId::new(1)), None); // another type
    /// assert_eq!(results.take::<u32>(RequestId::new(1)), Some(10));
    /// assert_eq!(results.take::<u32>(RequestId::new(1)), None); // taken
    /// ```
    pub fn take<T: Any>(&mut self, request: RequestId) -> Option<T> {
        let index = self
            .results
            .iter()
            .position(|r| r.request == request && r.is::<T>())?;
        let result = self.results.remove(index);
        result.downcast().ok()
    }

    /// The ids of the results not taken yet, in order.
    ///
    /// ```
    /// assert_eq!(pragma_runtime_core::AsyncResults::default().requests().count(), 0);
    /// ```
    pub fn requests(&self) -> impl Iterator<Item = RequestId> + '_ {
        self.results.iter().map(AsyncResult::request)
    }

    /// The number of results not taken yet.
    ///
    /// ```
    /// assert_eq!(pragma_runtime_core::AsyncResults::default().len(), 0);
    /// ```
    #[must_use]
    pub fn len(&self) -> usize {
        self.results.len()
    }

    /// Whether every result was taken.
    ///
    /// ```
    /// assert!(pragma_runtime_core::AsyncResults::default().is_empty());
    /// ```
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.results.is_empty()
    }
}

/// An event that asks the app to end after the current frame: any system can send it with an
/// `EventWriter<AppExit>`; runners stop when [`App::exit_requested`] says so.
///
/// [`App::exit_requested`]: https://docs.rs/pragma_runtime_app
///
/// ```
/// use pragma_runtime_core::AppExit;
/// use pragma_runtime_core::pragma_ecs::{EcsError, EventWriter};
///
/// fn quit_on_win(mut exit: EventWriter<AppExit>) -> Result<(), EcsError> {
///     exit.send(AppExit)
/// }
/// # let _ = quit_on_win;
/// ```
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct AppExit;
