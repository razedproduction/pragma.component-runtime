//! Time: clocks, the frame's time and the fixed step's (DECISIONS #12, #13).

use std::time::{Duration, Instant};

use pragma_core::base::Tick;

use crate::error::RuntimeError;

/// A monotonic clock, read once per frame by the runner into
/// [`FrameInput::now`](crate::FrameInput::now) (DECISIONS #13). Systems never read a clock: they
/// read [`FrameTime`] and [`FixedTime`].
///
/// Implemented by [`SystemClock`], [`ManualClock`] and every `FnMut() -> Duration + Send`.
///
/// ```
/// use std::time::Duration;
/// use pragma_runtime_core::Clock;
///
/// // A scripted clock: 10 ms, then 30 ms, then 40 ms.
/// let mut ticks = [10_u64, 30, 40].into_iter();
/// let mut clock = move || Duration::from_millis(ticks.next().unwrap_or(40));
/// assert_eq!(clock.now(), Duration::from_millis(10));
/// assert_eq!(clock.now(), Duration::from_millis(30));
/// ```
pub trait Clock: Send {
    /// The time since the clock started; never decreases.
    ///
    /// ```
    /// use pragma_runtime_core::{Clock, ManualClock};
    ///
    /// assert_eq!(ManualClock::new().now().as_nanos(), 0);
    /// ```
    fn now(&mut self) -> std::time::Duration;
}

impl<F: FnMut() -> Duration + Send> Clock for F {
    fn now(&mut self) -> Duration {
        self()
    }
}

/// The OS's monotonic clock (`std::time::Instant`), started when created.
///
/// ```
/// use pragma_runtime_core::{Clock, SystemClock};
///
/// let mut clock = SystemClock::new();
/// let a = clock.now();
/// assert!(clock.now() >= a);
/// ```
#[derive(Debug, Clone, Copy)]
pub struct SystemClock {
    start: Instant,
}

impl SystemClock {
    /// A clock starting now.
    ///
    /// ```
    /// let _ = pragma_runtime_core::SystemClock::new();
    /// ```
    #[must_use]
    pub fn new() -> Self {
        Self {
            start: Instant::now(),
        }
    }
}

impl Default for SystemClock {
    fn default() -> Self {
        Self::new()
    }
}

impl Clock for SystemClock {
    fn now(&mut self) -> Duration {
        self.start.elapsed()
    }
}

/// A clock moved by hand: for tests, replays and servers that step time themselves. With a step
/// ([`stepping`](Self::stepping)) every reading advances it first, so a runner reading it once
/// per frame runs at a fixed rate as fast as the machine can.
///
/// ```
/// use std::time::Duration;
/// use pragma_runtime_core::{Clock, ManualClock};
///
/// let mut clock = ManualClock::stepping(Duration::from_millis(16));
/// assert_eq!(clock.now(), Duration::from_millis(16));
/// assert_eq!(clock.now(), Duration::from_millis(32));
/// clock.advance(Duration::from_millis(100)); // a hitch
/// assert_eq!(clock.now(), Duration::from_millis(148));
/// ```
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ManualClock {
    now: Duration,
    step: Duration,
}

impl ManualClock {
    /// A clock at zero that moves only by [`advance`](Self::advance) and [`set`](Self::set).
    ///
    /// ```
    /// use pragma_runtime_core::{Clock, ManualClock};
    ///
    /// let mut clock = ManualClock::new();
    /// assert_eq!(clock.now(), clock.now());
    /// ```
    #[must_use]
    pub const fn new() -> Self {
        Self {
            now: Duration::ZERO,
            step: Duration::ZERO,
        }
    }

    /// A clock at zero that advances by `step` before every reading.
    ///
    /// ```
    /// use std::time::Duration;
    /// use pragma_runtime_core::{Clock, ManualClock};
    ///
    /// assert_eq!(ManualClock::stepping(Duration::from_secs(1)).now(), Duration::from_secs(1));
    /// ```
    #[must_use]
    pub const fn stepping(step: Duration) -> Self {
        Self {
            now: Duration::ZERO,
            step,
        }
    }

    /// Moves the clock forward (saturating).
    ///
    /// ```
    /// use std::time::Duration;
    /// use pragma_runtime_core::{Clock, ManualClock};
    ///
    /// let mut clock = ManualClock::new();
    /// clock.advance(Duration::from_millis(5));
    /// assert_eq!(clock.now(), Duration::from_millis(5));
    /// ```
    pub fn advance(&mut self, by: Duration) {
        self.now = self.now.saturating_add(by);
    }

    /// Sets the reading; a value earlier than the current one is ignored (the clock is
    /// monotonic).
    ///
    /// ```
    /// use std::time::Duration;
    /// use pragma_runtime_core::{Clock, ManualClock};
    ///
    /// let mut clock = ManualClock::new();
    /// clock.set(Duration::from_secs(2));
    /// clock.set(Duration::from_secs(1)); // ignored
    /// assert_eq!(clock.now(), Duration::from_secs(2));
    /// ```
    pub fn set(&mut self, now: Duration) {
        self.now = self.now.max(now);
    }
}

impl Clock for ManualClock {
    fn now(&mut self) -> Duration {
        self.advance(self.step);
        self.now
    }
}

/// What happens when the fixed step cannot catch up within `max_steps_per_frame`
/// (`docs/architecture.md` §7, DECISIONS #12, #39).
///
/// ```
/// use pragma_runtime_core::OverrunPolicy;
///
/// assert_eq!(OverrunPolicy::default(), OverrunPolicy::DropTime);
/// ```
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum OverrunPolicy {
    /// The whole steps that did not fit are dropped and counted; the fraction of a step is kept
    /// for interpolation. No spiral of death; for single-player games.
    #[default]
    DropTime,
    /// Nothing is dropped up to one frame's worth of steps (`max_steps_per_frame`); while a
    /// backlog remains, the virtual clock runs at `slowdown_percent` of its speed, so the game
    /// slows down instead of skipping. Steps beyond that bound are dropped and counted.
    SlowDown,
    /// Nothing is dropped and `max_delta` does not apply: the backlog is carried and reported
    /// ([`FixedTime::backlog`]). For networked lockstep and rollback.
    Strict,
}

/// The time settings of an app (DECISIONS #12, #13).
///
/// ```
/// use std::time::Duration;
/// use pragma_runtime_core::{OverrunPolicy, TimeConfig};
///
/// let config = TimeConfig::default()
///     .with_fixed_dt(Duration::from_millis(10))
///     .with_overrun(OverrunPolicy::Strict)
///     .validate()?;
/// assert_eq!(config.max_steps_per_frame(), 4);
/// assert!(TimeConfig::default().with_fixed_dt(Duration::ZERO).validate().is_err());
/// # Ok::<(), pragma_runtime_core::RuntimeError>(())
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TimeConfig {
    fixed_dt: Duration,
    max_steps_per_frame: u32,
    overrun: OverrunPolicy,
    slowdown_percent: u8,
    max_delta: Duration,
}

impl Default for TimeConfig {
    fn default() -> Self {
        Self {
            // 1/60 s rounded to a whole nanosecond.
            fixed_dt: Duration::from_nanos(16_666_667),
            max_steps_per_frame: 4,
            overrun: OverrunPolicy::DropTime,
            slowdown_percent: 50,
            max_delta: Duration::from_millis(250),
        }
    }
}

impl TimeConfig {
    /// The fixed step (default 1/60 s, rounded to 16 666 667 ns). Must not be zero.
    ///
    /// ```
    /// use std::time::Duration;
    /// let config = pragma_runtime_core::TimeConfig::default().with_fixed_dt(Duration::from_millis(20));
    /// assert_eq!(config.fixed_dt(), Duration::from_millis(20));
    /// ```
    #[must_use]
    pub const fn with_fixed_dt(mut self, dt: Duration) -> Self {
        self.fixed_dt = dt;
        self
    }

    /// The most fixed steps a frame runs (default 4). Must not be zero.
    ///
    /// ```
    /// let config = pragma_runtime_core::TimeConfig::default().with_max_steps_per_frame(8);
    /// assert_eq!(config.max_steps_per_frame(), 8);
    /// ```
    #[must_use]
    pub const fn with_max_steps_per_frame(mut self, steps: u32) -> Self {
        self.max_steps_per_frame = steps;
        self
    }

    /// The overrun policy (default [`OverrunPolicy::DropTime`]).
    ///
    /// ```
    /// use pragma_runtime_core::{OverrunPolicy, TimeConfig};
    /// let config = TimeConfig::default().with_overrun(OverrunPolicy::SlowDown);
    /// assert_eq!(config.overrun(), OverrunPolicy::SlowDown);
    /// ```
    #[must_use]
    pub const fn with_overrun(mut self, policy: OverrunPolicy) -> Self {
        self.overrun = policy;
        self
    }

    /// The speed of the virtual clock while [`OverrunPolicy::SlowDown`] has a backlog, in percent
    /// (default 50, valid 1..=99).
    ///
    /// ```
    /// let config = pragma_runtime_core::TimeConfig::default().with_slowdown_percent(75);
    /// assert_eq!(config.slowdown_percent(), 75);
    /// ```
    #[must_use]
    pub const fn with_slowdown_percent(mut self, percent: u8) -> Self {
        self.slowdown_percent = percent;
        self
    }

    /// The longest frame the virtual clock accepts (default 250 ms); a longer one is clamped
    /// and the clamped time counted. Not applied with [`OverrunPolicy::Strict`]. Must not be
    /// zero.
    ///
    /// ```
    /// use std::time::Duration;
    /// let config = pragma_runtime_core::TimeConfig::default().with_max_delta(Duration::from_millis(100));
    /// assert_eq!(config.max_delta(), Duration::from_millis(100));
    /// ```
    #[must_use]
    pub const fn with_max_delta(mut self, max_delta: Duration) -> Self {
        self.max_delta = max_delta;
        self
    }

    /// The fixed step.
    ///
    /// ```
    /// assert_eq!(pragma_runtime_core::TimeConfig::default().fixed_dt().as_nanos(), 16_666_667);
    /// ```
    #[must_use]
    pub const fn fixed_dt(&self) -> Duration {
        self.fixed_dt
    }

    /// The most fixed steps per frame.
    ///
    /// ```
    /// assert_eq!(pragma_runtime_core::TimeConfig::default().max_steps_per_frame(), 4);
    /// ```
    #[must_use]
    pub const fn max_steps_per_frame(&self) -> u32 {
        self.max_steps_per_frame
    }

    /// The overrun policy.
    ///
    /// ```
    /// use pragma_runtime_core::{OverrunPolicy, TimeConfig};
    /// assert_eq!(TimeConfig::default().overrun(), OverrunPolicy::DropTime);
    /// ```
    #[must_use]
    pub const fn overrun(&self) -> OverrunPolicy {
        self.overrun
    }

    /// The speed of the virtual clock while slowing down, in percent.
    ///
    /// ```
    /// assert_eq!(pragma_runtime_core::TimeConfig::default().slowdown_percent(), 50);
    /// ```
    #[must_use]
    pub const fn slowdown_percent(&self) -> u8 {
        self.slowdown_percent
    }

    /// The longest frame the virtual clock accepts.
    ///
    /// ```
    /// assert_eq!(pragma_runtime_core::TimeConfig::default().max_delta().as_millis(), 250);
    /// ```
    #[must_use]
    pub const fn max_delta(&self) -> Duration {
        self.max_delta
    }

    /// Checks the ranges.
    ///
    /// ```
    /// use pragma_runtime_core::TimeConfig;
    ///
    /// assert!(TimeConfig::default().validate().is_ok());
    /// assert!(TimeConfig::default().with_max_steps_per_frame(0).validate().is_err());
    /// assert!(TimeConfig::default().with_slowdown_percent(100).validate().is_err());
    /// ```
    ///
    /// # Errors
    ///
    /// [`RuntimeError::InvalidConfig`] for a zero `fixed_dt`, `max_steps_per_frame` or
    /// `max_delta`, or a `slowdown_percent` outside 1..=99.
    pub const fn validate(self) -> Result<Self, RuntimeError> {
        let reason = if self.fixed_dt.is_zero() {
            "the fixed step must not be zero"
        } else if self.max_steps_per_frame == 0 {
            "max_steps_per_frame must not be zero"
        } else if self.max_delta.is_zero() {
            "max_delta must not be zero"
        } else if self.slowdown_percent == 0 || self.slowdown_percent > 99 {
            "slowdown_percent must be in 1..=99"
        } else {
            return Ok(self);
        };
        Err(RuntimeError::InvalidConfig { reason })
    }
}

/// The game's control of its virtual clock: a world resource the game writes (a pause menu, a
/// slow-motion effect), read by the runtime at the start of the next frame.
///
/// A scale that is not finite or is negative is ignored (1.0 is used).
///
/// ```
/// use pragma_runtime_core::TimeControl;
///
/// let mut control = TimeControl::default();
/// assert_eq!((control.scale, control.paused), (1.0, false));
/// control.paused = true;
/// ```
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct TimeControl {
    /// The game's time scale: 0.5 is half speed.
    pub scale: f64,
    /// Whether virtual time stands still (no fixed steps run).
    pub paused: bool,
}

impl Default for TimeControl {
    fn default() -> Self {
        Self {
            scale: 1.0,
            paused: false,
        }
    }
}

impl TimeControl {
    /// The scale to apply: `scale` if it is finite and not negative, else 1.0.
    ///
    /// ```
    /// use pragma_runtime_core::TimeControl;
    ///
    /// let mut control = TimeControl::default();
    /// control.scale = f64::NAN;
    /// assert_eq!(control.effective_scale(), 1.0);
    /// ```
    #[must_use]
    pub fn effective_scale(&self) -> f64 {
        if self.scale.is_finite() && self.scale >= 0.0 {
            self.scale
        } else {
            1.0
        }
    }
}

/// The time of the current frame: a world resource, written only at the start of a frame
/// (DECISIONS #13). Systems read time from here, never from a clock.
///
/// ```
/// use pragma_runtime_core::FrameTime;
///
/// let time = FrameTime::default();
/// assert_eq!(time.frame.get(), 0);
/// assert_eq!(time.delta_secs(), 0.0);
/// ```
#[derive(Debug, Clone, Copy, Default, PartialEq)]
#[non_exhaustive]
pub struct FrameTime {
    /// The frame's index, from 0.
    pub frame: Tick,
    /// The measured time since the previous frame, unclamped (diagnostics only).
    pub real_delta: Duration,
    /// The virtual time of this frame: clamped to `max_delta`, scaled, slowed while
    /// [`OverrunPolicy::SlowDown`] has a backlog, zero when paused.
    pub delta: Duration,
    /// The virtual time since start.
    pub elapsed: Duration,
    /// The time scale applied.
    pub scale: f64,
    /// Whether virtual time stood still.
    pub paused: bool,
    /// The real time `max_delta` cut from this frame.
    pub clamped: Duration,
    /// Whether the app is suspended (`Lifecycle::Suspended`): the render stage does not run.
    pub suspended: bool,
    /// The fixed steps of this frame that a `ControlEvent::Step` asked for while paused.
    pub stepped: u32,
}

impl FrameTime {
    /// [`delta`](Self::delta) in seconds, for convenience (derived per frame, never
    /// accumulated).
    ///
    /// ```
    /// let time = pragma_runtime_core::FrameTime::default();
    /// assert_eq!(time.delta_secs(), 0.0);
    /// ```
    #[must_use]
    pub fn delta_secs(&self) -> f32 {
        self.delta.as_secs_f32()
    }

    /// [`elapsed`](Self::elapsed) in seconds.
    ///
    /// ```
    /// assert_eq!(pragma_runtime_core::FrameTime::default().elapsed_secs(), 0.0);
    /// ```
    #[must_use]
    pub fn elapsed_secs(&self) -> f64 {
        self.elapsed.as_secs_f64()
    }
}

/// The time of the fixed step: a world resource (DECISIONS #12). During `FixedUpdate`, `step`
/// is the index of the step running; after the fixed steps of a frame, `alpha` is the fraction of
/// a step accumulated, for interpolation.
///
/// ```
/// use std::time::Duration;
/// use pragma_runtime_core::FixedTime;
///
/// let fixed = FixedTime::new(Duration::from_millis(10));
/// assert_eq!(fixed.dt_secs(), 0.01);
/// assert_eq!(fixed.step.get(), 0);
/// ```
#[derive(Debug, Clone, Copy, Default, PartialEq)]
#[non_exhaustive]
pub struct FixedTime {
    /// The index of the current (or, outside `FixedUpdate`, the next) fixed step since start.
    pub step: Tick,
    /// The fixed step.
    pub dt: Duration,
    /// The accumulated fraction of a step, in `[0, 1)`.
    pub alpha: f32,
    /// Whole steps of time still to simulate (carried by `Strict` and `SlowDown`).
    pub backlog: Duration,
    /// The number of fixed steps this frame runs.
    pub steps_this_frame: u32,
}

impl FixedTime {
    /// The fixed time before the first step.
    ///
    /// ```
    /// use std::time::Duration;
    /// assert_eq!(pragma_runtime_core::FixedTime::new(Duration::from_millis(5)).dt.as_millis(), 5);
    /// ```
    #[must_use]
    pub fn new(dt: Duration) -> Self {
        Self {
            dt,
            ..Self::default()
        }
    }

    /// [`dt`](Self::dt) in seconds.
    ///
    /// ```
    /// use std::time::Duration;
    /// assert_eq!(pragma_runtime_core::FixedTime::new(Duration::from_millis(250)).dt_secs(), 0.25);
    /// ```
    #[must_use]
    pub fn dt_secs(&self) -> f32 {
        self.dt.as_secs_f32()
    }
}
