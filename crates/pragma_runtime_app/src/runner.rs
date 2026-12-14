//! Runners: what drives frames (`docs/architecture.md` §14, DECISIONS #36).

use std::fmt;
use std::path::PathBuf;

use crate::app::App;
use crate::core::{Clock, FrameInput, ManualClock, RuntimeError, SystemClock};

/// What a run did.
///
/// ```
/// let summary = pragma_runtime_app::RunSummary::default();
/// assert_eq!(summary.frames, 0);
/// ```
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct RunSummary {
    /// Frames run.
    pub frames: u64,
    /// Whether the run ended because the app asked to exit.
    pub exit_requested: bool,
    /// Faults the frames contained (from the report's totals).
    pub faults: u64,
}

impl RunSummary {
    /// A summary of `frames` frames.
    ///
    /// ```
    /// let summary = pragma_runtime_app::RunSummary::new(3, true, 0);
    /// assert!(summary.exit_requested);
    /// ```
    #[must_use]
    pub fn new(frames: u64, exit_requested: bool, faults: u64) -> Self {
        Self {
            frames,
            exit_requested,
            faults,
        }
    }
}

/// The hook for whatever owns the loop (DECISIONS #36): a runner builds each frame's
/// [`FrameInput`] — reads its clock, pumps its events, collects ready async results — and calls
/// [`App::frame`], until it decides to stop. [`HeadlessRunner`] is the one in this crate; the
/// platform runner, which drives frames from the OS event loop on the main thread, lives in
/// pragma.engine and implements this trait (or calls [`App::frame`] itself).
///
/// ```
/// use std::time::Duration;
/// use pragma_runtime_app::{App, AppConfig, RunSummary, Runner};
/// use pragma_runtime_app::core::{FrameInput, RuntimeError};
///
/// /// Runs frames until a "window" closes after five frames.
/// struct FakeWindow;
///
/// impl Runner for FakeWindow {
///     fn run(self, app: &mut App) -> Result<RunSummary, RuntimeError> {
///         let mut input = FrameInput::new();
///         let mut frames = 0;
///         while !app.exit_requested() {
///             frames += 1;
///             input.clear();
///             input.now = Duration::from_millis(16 * frames);
///             if frames == 5 {
///                 input.control.push(pragma_runtime_app::core::ControlEvent::Exit);
///             }
///             app.frame(&mut input)?;
///         }
///         Ok(RunSummary::new(frames, true, 0))
///     }
/// }
///
/// let mut app = App::builder(AppConfig::default().with_workers(1))?.build()?;
/// assert_eq!(app.run(FakeWindow)?.frames, 5);
/// # Ok::<(), RuntimeError>(())
/// ```
pub trait Runner {
    /// Drives frames of a started app.
    ///
    /// ```
    /// use pragma_runtime_app::{App, AppConfig, HeadlessRunner, Runner};
    ///
    /// let mut app = App::builder(AppConfig::default().with_workers(1))?.build()?;
    /// app.start()?;
    /// let summary = HeadlessRunner::frames(2).run(&mut app)?;
    /// assert_eq!(summary.frames, 2);
    /// # Ok::<(), pragma_runtime_app::core::RuntimeError>(())
    /// ```
    ///
    /// # Errors
    ///
    /// The errors of [`App::frame`] (an app that is not running), or the runner's own.
    fn run(self, app: &mut App) -> Result<RunSummary, RuntimeError>;

    /// The directory the app should keep its files in, if the runner knows it (the platform
    /// runner knows the OS's per-user directory). [`App::run`] sets it before starting the app;
    /// the default is `None`, which keeps [`AppConfig::data_dir`](crate::AppConfig::data_dir).
    ///
    /// ```
    /// use std::path::PathBuf;
    /// use pragma_runtime_app::{App, AppConfig, HeadlessRunner, RunSummary, Runner};
    /// use pragma_runtime_app::core::RuntimeError;
    ///
    /// struct Platform(HeadlessRunner);
    /// impl Runner for Platform {
    ///     fn run(self, app: &mut App) -> Result<RunSummary, RuntimeError> {
    ///         self.0.run(app)
    ///     }
    ///     fn data_dir(&self) -> Option<PathBuf> {
    ///         Some(PathBuf::from("per-user"))
    ///     }
    /// }
    ///
    /// let mut app = App::builder(AppConfig::default().with_workers(1))?.build()?;
    /// app.run(Platform(HeadlessRunner::frames(1)))?;
    /// assert_eq!(app.data_dir(), std::path::Path::new("per-user"));
    /// # Ok::<(), RuntimeError>(())
    /// ```
    fn data_dir(&self) -> Option<PathBuf> {
        None
    }
}

/// A hook that edits each frame's input: `(frame index, input)`.
type InputHook = Box<dyn FnMut(u64, &mut FrameInput)>;

/// A runner without a window: a number of frames or until the app asks to exit, on the system
/// clock or as fast as possible on a [`ManualClock`]. What tests, servers and CI use.
///
/// ```
/// use std::time::Duration;
/// use pragma_runtime_app::{App, AppConfig, HeadlessRunner};
/// use pragma_runtime_app::core::ControlEvent;
///
/// let mut app = App::builder(AppConfig::default().with_workers(1))?.build()?;
/// // As fast as possible at 60 Hz, pausing from frame 10 on.
/// let runner = HeadlessRunner::frames(20)
///     .with_fixed_delta(Duration::from_nanos(16_666_667))
///     .with_input(|frame, input| {
///         if frame == 10 {
///             input.control.push(ControlEvent::SetPaused(true));
///         }
///     });
/// let summary = app.run(runner)?;
/// assert_eq!(summary.frames, 20);
/// assert_eq!(app.report().map(|r| r.totals.fixed_steps), Some(10));
/// # Ok::<(), pragma_runtime_app::core::RuntimeError>(())
/// ```
pub struct HeadlessRunner {
    limit: Option<u64>,
    clock: Box<dyn Clock>,
    hook: Option<InputHook>,
}

impl fmt::Debug for HeadlessRunner {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HeadlessRunner")
            .field("limit", &self.limit)
            .finish_non_exhaustive()
    }
}

impl HeadlessRunner {
    /// Runs `frames` frames (fewer if the app asks to exit) on the system clock.
    ///
    /// ```
    /// let _ = pragma_runtime_app::HeadlessRunner::frames(600);
    /// ```
    #[must_use]
    pub fn frames(frames: u64) -> Self {
        Self {
            limit: Some(frames),
            clock: Box::new(SystemClock::new()),
            hook: None,
        }
    }

    /// Runs until the app asks to exit ([`AppExit`](crate::core::AppExit) or
    /// [`ControlEvent::Exit`](crate::core::ControlEvent::Exit)), on the system clock.
    ///
    /// ```
    /// use pragma_runtime_app::{App, AppConfig, HeadlessRunner};
    /// use pragma_runtime_app::core::ControlEvent;
    ///
    /// let mut app = App::builder(AppConfig::default().with_workers(1))?.build()?;
    /// let runner = HeadlessRunner::until_exit().with_input(|frame, input| {
    ///     if frame == 3 {
    ///         input.control.push(ControlEvent::Exit);
    ///     }
    /// });
    /// assert_eq!(app.run(runner)?.frames, 4);
    /// # Ok::<(), pragma_runtime_app::core::RuntimeError>(())
    /// ```
    #[must_use]
    pub fn until_exit() -> Self {
        Self {
            limit: None,
            clock: Box::new(SystemClock::new()),
            hook: None,
        }
    }

    /// Reads time from `clock` instead of the system clock.
    ///
    /// ```
    /// use std::time::Duration;
    /// use pragma_runtime_app::HeadlessRunner;
    ///
    /// let mut frame = 0_u64;
    /// let _ = HeadlessRunner::frames(10).with_clock(move || {
    ///     frame += 1;
    ///     Duration::from_millis(frame * frame) // speeding up
    /// });
    /// ```
    #[must_use]
    pub fn with_clock(mut self, clock: impl Clock + 'static) -> Self {
        self.clock = Box::new(clock);
        self
    }

    /// Runs as fast as possible with every frame `delta` long: a
    /// [`ManualClock::stepping`] clock.
    ///
    /// ```
    /// use std::time::Duration;
    /// let _ = pragma_runtime_app::HeadlessRunner::frames(10).with_fixed_delta(Duration::from_millis(16));
    /// ```
    #[must_use]
    pub fn with_fixed_delta(self, delta: std::time::Duration) -> Self {
        self.with_clock(ManualClock::stepping(delta))
    }

    /// Calls `hook` with each frame's index (from 0) and input before the frame: scripted
    /// control events and results.
    ///
    /// ```
    /// use pragma_runtime_app::HeadlessRunner;
    /// use pragma_runtime_app::core::ControlEvent;
    ///
    /// let _ = HeadlessRunner::frames(10).with_input(|frame, input| {
    ///     if frame % 2 == 0 {
    ///         input.control.push(ControlEvent::SetTimeScale(0.5));
    ///     }
    /// });
    /// ```
    #[must_use]
    pub fn with_input(mut self, hook: impl FnMut(u64, &mut FrameInput) + 'static) -> Self {
        self.hook = Some(Box::new(hook));
        self
    }
}

impl Runner for HeadlessRunner {
    fn run(mut self, app: &mut App) -> Result<RunSummary, RuntimeError> {
        let mut input = FrameInput::new();
        let mut frames = 0_u64;
        while self.limit.is_none_or(|limit| frames < limit) && !app.exit_requested() {
            input.clear();
            input.now = self.clock.now();
            if let Some(hook) = &mut self.hook {
                hook(frames, &mut input);
            }
            app.frame(&mut input)?;
            frames = frames.saturating_add(1);
        }
        let faults = app.report().map_or(0, |r| r.totals.faults);
        Ok(RunSummary::new(frames, app.exit_requested(), faults))
    }
}
