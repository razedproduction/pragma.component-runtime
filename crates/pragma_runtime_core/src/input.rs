//! `FrameInput`: everything that enters a frame from outside (DECISIONS #28).

use std::any::{Any, TypeId};
use std::fmt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use pragma_ecs::{Event, World};

use crate::error::RuntimeError;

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
    /// While paused, run this many fixed steps (a single step of an editor or a debugger): at
    /// most `max_steps_per_frame` per frame, the rest in the next frames; each advances virtual
    /// time by one `fixed_dt`. Requests add up; unpausing drops what is left.
    Step(u32),
    /// The app goes to the background (minimized, unfocused, an OS suspend): it becomes
    /// [`Lifecycle::Suspended`](crate::Lifecycle::Suspended) from this frame on. Sent by the
    /// runner.
    Suspend,
    /// The app comes back to the foreground: [`Lifecycle::Running`](crate::Lifecycle::Running)
    /// from this frame on.
    Resume,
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
    /// The runner's own events (window, input devices, OS), delivered into the world's
    /// `Events<T>` at the start of the frame, in the order they were sent per type
    /// ([`ExternalEvents`]).
    pub events: ExternalEvents,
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
        self.events.clear();
    }
}

/// One type's queue of [`ExternalEvents`].
trait Lane: Send {
    fn ty(&self) -> TypeId;
    fn as_any_mut(&mut self) -> &mut dyn Any;
    fn len(&self) -> usize;
    fn clear(&mut self);
    /// Sends every queued event into the world's `Events<T>`; returns the number dropped.
    fn deliver(&mut self, world: &mut World) -> usize;
}

struct Queue<T>(Vec<T>);

impl<T: Event> Lane for Queue<T> {
    fn ty(&self) -> TypeId {
        TypeId::of::<T>()
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        &mut self.0
    }
    fn len(&self) -> usize {
        self.0.len()
    }
    fn clear(&mut self) {
        self.0.clear();
    }
    fn deliver(&mut self, world: &mut World) -> usize {
        let mut dropped = 0_usize;
        for event in self.0.drain(..) {
            if world.send_event(event).is_err() {
                dropped = dropped.saturating_add(1);
            }
        }
        dropped
    }
}

/// The runner's events for a frame, of any types (the runner hook, `docs/architecture.md` §14):
/// window and device events of pragma.engine's platform runner, an editor's tool requests. The
/// app sends them into the world's `Events<T>` at the start of the frame, before `First`, so
/// systems read them with an ordinary `EventReader<T>` in every phase of the frame.
///
/// One queue per type, kept with its capacity when the input is cleared: a runner that sends
/// the same kinds of events every frame allocates nothing after the first frames. Types are
/// delivered in the order they were first sent; events of one type in the order they were sent.
///
/// ```
/// use pragma_runtime_core::FrameInput;
///
/// #[derive(Debug, PartialEq)]
/// enum WindowEvent { Resized(u32, u32), CloseRequested }
///
/// let mut input = FrameInput::new();
/// input.events.send(WindowEvent::Resized(1280, 720))?;
/// input.events.send(WindowEvent::CloseRequested)?;
/// assert_eq!(input.events.len(), 2);
/// input.clear();
/// assert!(input.events.is_empty());
/// # Ok::<(), pragma_runtime_core::RuntimeError>(())
/// ```
#[derive(Default)]
pub struct ExternalEvents {
    lanes: Vec<Box<dyn Lane>>,
}

impl fmt::Debug for ExternalEvents {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ExternalEvents")
            .field("types", &self.lanes.len())
            .field("events", &self.len())
            .finish()
    }
}

impl ExternalEvents {
    /// Queues `event` for the next frame.
    ///
    /// ```
    /// let mut events = pragma_runtime_core::ExternalEvents::default();
    /// events.send(42_u32)?;
    /// assert_eq!(events.len(), 1);
    /// # Ok::<(), pragma_runtime_core::RuntimeError>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`RuntimeError::OutOfMemory`] if a queue cannot grow; the event is dropped.
    pub fn send<T: Event>(&mut self, event: T) -> Result<(), RuntimeError> {
        let oom = |_| RuntimeError::OutOfMemory {
            what: "the runner's events",
        };
        let ty = TypeId::of::<T>();
        if !self.lanes.iter().any(|lane| lane.ty() == ty) {
            self.lanes.try_reserve(1).map_err(oom)?;
            self.lanes.push(Box::new(Queue::<T>(Vec::new())));
        }
        let queue = self
            .lanes
            .iter_mut()
            .find(|lane| lane.ty() == ty)
            .and_then(|lane| lane.as_any_mut().downcast_mut::<Vec<T>>())
            .ok_or(RuntimeError::OutOfMemory {
                what: "the runner's events",
            })?;
        queue.try_reserve(1).map_err(oom)?;
        queue.push(event);
        Ok(())
    }

    /// The number of queued events of every type.
    ///
    /// ```
    /// assert_eq!(pragma_runtime_core::ExternalEvents::default().len(), 0);
    /// ```
    #[must_use]
    pub fn len(&self) -> usize {
        self.lanes
            .iter()
            .fold(0_usize, |sum, lane| sum.saturating_add(lane.len()))
    }

    /// Whether no event is queued.
    ///
    /// ```
    /// assert!(pragma_runtime_core::ExternalEvents::default().is_empty());
    /// ```
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.lanes.iter().all(|lane| lane.len() == 0)
    }

    /// Drops the queued events, keeping the queues and their capacity.
    ///
    /// ```
    /// let mut events = pragma_runtime_core::ExternalEvents::default();
    /// events.send('x')?;
    /// events.clear();
    /// assert!(events.is_empty());
    /// # Ok::<(), pragma_runtime_core::RuntimeError>(())
    /// ```
    pub fn clear(&mut self) {
        for lane in &mut self.lanes {
            lane.clear();
        }
    }

    /// Sends every queued event into `world` (`World::send_event`), emptying the queues; returns
    /// the number of events the world could not take (out of memory). The app calls it at the
    /// start of a frame.
    ///
    /// ```
    /// use pragma_runtime_core::ExternalEvents;
    /// use pragma_runtime_core::pragma_ecs::{EventCursor, Events, World};
    ///
    /// let mut world = World::new();
    /// let mut events = ExternalEvents::default();
    /// events.send("resized")?;
    /// assert_eq!(events.deliver(&mut world), 0);
    /// let sent = world.resource::<Events<&str>>().ok_or("no events")?;
    /// assert_eq!(EventCursor::default().read(&sent).copied().collect::<Vec<_>>(), ["resized"]);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn deliver(&mut self, world: &mut World) -> usize {
        self.lanes
            .iter_mut()
            .fold(0_usize, |sum, lane| sum.saturating_add(lane.deliver(world)))
    }
}

/// Where the app keeps its files (crash reports, the sentinel, settings, recovery snapshots;
/// `docs/architecture.md` §11.6): a world resource inserted when the app starts, from
/// `AppConfig::data_dir` or the runner's `Runner::data_dir`. Modules read it at
/// `start`.
///
/// ```
/// use std::path::Path;
/// use pragma_runtime_core::DataDir;
///
/// let dir = DataDir::new("saves");
/// assert_eq!(dir.path(), Path::new("saves"));
/// assert_eq!(DataDir::default().path(), Path::new(DataDir::DEFAULT));
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DataDir(PathBuf);

impl Default for DataDir {
    fn default() -> Self {
        Self(PathBuf::from(Self::DEFAULT))
    }
}

impl DataDir {
    /// The default: `./data`, relative to the working directory.
    pub const DEFAULT: &'static str = "./data";

    /// The directory `path`.
    ///
    /// ```
    /// let _ = pragma_runtime_core::DataDir::new("/var/lib/game");
    /// ```
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self(path.into())
    }

    /// The directory.
    ///
    /// ```
    /// let dir = pragma_runtime_core::DataDir::new("d");
    /// assert_eq!(dir.path().to_str(), Some("d"));
    /// ```
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.0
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
