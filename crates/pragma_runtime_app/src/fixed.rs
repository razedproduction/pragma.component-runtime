//! The fixed-step accumulator (DECISIONS #12, #13, #39).

use std::time::Duration;

use crate::core::{OverrunPolicy, RuntimeError, TimeConfig, TimeControl};

/// What a frame's time comes to: its virtual delta and the fixed steps it runs.
///
/// ```
/// use std::time::Duration;
/// use pragma_runtime_app::FixedStep;
/// use pragma_runtime_app::core::{TimeConfig, TimeControl};
///
/// let mut fixed = FixedStep::new(TimeConfig::default().with_fixed_dt(Duration::from_millis(10)))?;
/// let plan = fixed.advance(Duration::from_millis(25), TimeControl::default());
/// assert_eq!((plan.steps, plan.backlog), (2, Duration::ZERO));
/// assert_eq!(plan.alpha, 0.5);
/// # Ok::<(), pragma_runtime_app::core::RuntimeError>(())
/// ```
#[derive(Debug, Clone, Copy, Default, PartialEq)]
#[non_exhaustive]
pub struct StepPlan {
    /// The frame's virtual time (what `FrameTime::delta` reports).
    pub delta: Duration,
    /// The real time `max_delta` cut off.
    pub clamped: Duration,
    /// The fixed steps to run, at most `max_steps_per_frame`.
    pub steps: u32,
    /// The virtual time the overrun policy dropped.
    pub dropped: Duration,
    /// Whole steps of time left in the accumulator.
    pub backlog: Duration,
    /// The fraction of a step left in the accumulator, in `[0, 1)`.
    pub alpha: f32,
    /// Whether the frame's delta was slowed ([`OverrunPolicy::SlowDown`]).
    pub slowed: bool,
}

/// The one accumulator of an app (DECISIONS #12): turns a frame's real time into its virtual
/// delta and the number of fixed steps, with the overrun policy and `max_delta`.
///
/// All arithmetic is in integer nanoseconds (saturating); only `alpha` and a time scale other
/// than 1 use floating point. The algorithm, per frame:
///
/// 1. `base` = 0 when paused; else the real delta, clamped to `max_delta` unless the policy is
///    [`Strict`](OverrunPolicy::Strict) (the cut is `clamped`);
/// 2. `delta` = `base` × scale (rounded to a nanosecond), then × `slowdown_percent` / 100
///    (rounded down) if the previous frame ended with a [`SlowDown`](OverrunPolicy::SlowDown)
///    backlog;
/// 3. the accumulator gains `delta`; `steps` = min(accumulator / dt, `max_steps_per_frame`),
///    and the accumulator loses `steps` × dt;
/// 4. if a whole step is still left: `DropTime` drops every whole step; `SlowDown` keeps at
///    most `max_steps_per_frame` whole steps and drops the rest; `Strict` keeps everything;
/// 5. `backlog` = the whole steps left, `alpha` = the fraction of a step left.
///
/// ```
/// use std::time::Duration;
/// use pragma_runtime_app::FixedStep;
/// use pragma_runtime_app::core::{OverrunPolicy, TimeConfig, TimeControl};
///
/// let config = TimeConfig::default()
///     .with_fixed_dt(Duration::from_millis(10))
///     .with_max_steps_per_frame(2);
/// let mut fixed = FixedStep::new(config)?;
/// // 45 ms: two steps run, two more do not fit and are dropped, 5 ms are kept.
/// let plan = fixed.advance(Duration::from_millis(45), TimeControl::default());
/// assert_eq!((plan.steps, plan.dropped), (2, Duration::from_millis(20)));
///
/// let mut strict = FixedStep::new(config.with_overrun(OverrunPolicy::Strict))?;
/// let plan = strict.advance(Duration::from_millis(45), TimeControl::default());
/// assert_eq!((plan.steps, plan.backlog), (2, Duration::from_millis(20)));
/// # Ok::<(), pragma_runtime_app::core::RuntimeError>(())
/// ```
#[derive(Debug, Clone)]
pub struct FixedStep {
    config: TimeConfig,
    /// Nanoseconds accumulated.
    accumulated: u64,
    /// Whether the last frame ended with a `SlowDown` backlog.
    slowing: bool,
}

/// The largest `f32` below 1.
const ALPHA_MAX: f32 = 1.0 - f32::EPSILON / 2.0;

fn nanos(duration: Duration) -> u64 {
    u64::try_from(duration.as_nanos()).unwrap_or(u64::MAX)
}

/// `ns` × `scale`, rounded, saturating; 1.0 is exact.
fn scaled(ns: u64, scale: f64) -> u64 {
    if scale == 1.0 {
        return ns;
    }
    let product = (ns as f64 * scale).round();
    if product.is_nan() || product <= 0.0 {
        0
    } else if product >= u64::MAX as f64 {
        u64::MAX
    } else {
        product as u64
    }
}

impl FixedStep {
    /// An empty accumulator.
    ///
    /// ```
    /// use pragma_runtime_app::FixedStep;
    /// use pragma_runtime_app::core::TimeConfig;
    ///
    /// assert!(FixedStep::new(TimeConfig::default()).is_ok());
    /// assert!(FixedStep::new(TimeConfig::default().with_max_steps_per_frame(0)).is_err());
    /// ```
    ///
    /// # Errors
    ///
    /// [`RuntimeError::InvalidConfig`] for an invalid `config` ([`TimeConfig::validate`]).
    pub fn new(config: TimeConfig) -> Result<Self, RuntimeError> {
        Ok(Self {
            config: config.validate()?,
            accumulated: 0,
            slowing: false,
        })
    }

    /// The configuration.
    ///
    /// ```
    /// use pragma_runtime_app::FixedStep;
    /// use pragma_runtime_app::core::TimeConfig;
    ///
    /// let fixed = FixedStep::new(TimeConfig::default())?;
    /// assert_eq!(fixed.config().max_steps_per_frame(), 4);
    /// # Ok::<(), pragma_runtime_app::core::RuntimeError>(())
    /// ```
    #[must_use]
    pub fn config(&self) -> &TimeConfig {
        &self.config
    }

    /// The time in the accumulator.
    ///
    /// ```
    /// use std::time::Duration;
    /// use pragma_runtime_app::FixedStep;
    /// use pragma_runtime_app::core::{TimeConfig, TimeControl};
    ///
    /// let mut fixed = FixedStep::new(TimeConfig::default().with_fixed_dt(Duration::from_millis(10)))?;
    /// fixed.advance(Duration::from_millis(3), TimeControl::default());
    /// assert_eq!(fixed.accumulated(), Duration::from_millis(3));
    /// # Ok::<(), pragma_runtime_app::core::RuntimeError>(())
    /// ```
    #[must_use]
    pub fn accumulated(&self) -> Duration {
        Duration::from_nanos(self.accumulated)
    }

    /// Advances by one frame of `real_delta` under `control` (see the type's docs). Does not
    /// allocate.
    ///
    /// ```
    /// use std::time::Duration;
    /// use pragma_runtime_app::FixedStep;
    /// use pragma_runtime_app::core::{TimeConfig, TimeControl};
    ///
    /// let mut fixed = FixedStep::new(TimeConfig::default())?;
    /// let mut paused = TimeControl::default();
    /// paused.paused = true;
    /// let plan = fixed.advance(Duration::from_secs(1), paused);
    /// assert_eq!((plan.delta, plan.steps), (Duration::ZERO, 0));
    /// # Ok::<(), pragma_runtime_app::core::RuntimeError>(())
    /// ```
    pub fn advance(&mut self, real_delta: Duration, control: TimeControl) -> StepPlan {
        let config = &self.config;
        let dt = nanos(config.fixed_dt()).max(1);
        let max_steps = u64::from(config.max_steps_per_frame());
        let policy = config.overrun();
        let real = nanos(real_delta);

        let base = if control.paused {
            0
        } else if policy == OverrunPolicy::Strict {
            real
        } else {
            real.min(nanos(config.max_delta()))
        };
        let clamped = if control.paused {
            0
        } else {
            real.saturating_sub(base)
        };
        let mut delta = scaled(base, control.effective_scale());
        let slowed = self.slowing && policy == OverrunPolicy::SlowDown;
        if slowed {
            let slow = u128::from(delta)
                .saturating_mul(u128::from(config.slowdown_percent()))
                .checked_div(100)
                .unwrap_or(0);
            delta = u64::try_from(slow).unwrap_or(u64::MAX);
        }

        let mut acc = self.accumulated.saturating_add(delta);
        let whole = acc.checked_div(dt).unwrap_or(0);
        let steps = whole.min(max_steps);
        acc = acc.saturating_sub(steps.saturating_mul(dt));

        let fraction = acc.checked_rem(dt).unwrap_or(0);
        let left = acc.saturating_sub(fraction);
        let dropped = match policy {
            OverrunPolicy::DropTime => left,
            OverrunPolicy::SlowDown => left.saturating_sub(max_steps.saturating_mul(dt)),
            OverrunPolicy::Strict => 0,
        };
        acc = acc.saturating_sub(dropped);
        self.accumulated = acc;
        self.slowing = policy == OverrunPolicy::SlowDown && acc >= dt;

        StepPlan {
            delta: Duration::from_nanos(delta),
            clamped: Duration::from_nanos(clamped),
            steps: u32::try_from(steps).unwrap_or(u32::MAX),
            dropped: Duration::from_nanos(dropped),
            backlog: Duration::from_nanos(acc.saturating_sub(fraction)),
            // `fraction < dt`, but rounding to `f32` can reach 1.0 for a long `dt`.
            alpha: ((fraction as f64 / dt as f64) as f32).min(ALPHA_MAX),
            slowed,
        }
    }
}
